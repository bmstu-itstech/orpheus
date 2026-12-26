//! Script plugins: Luau in a sandbox on a dedicated thread (PLG-02, §15.2).
//!
//! Sandbox:
//! * only the `coroutine`, `table`, `string`, `utf8`, `bit32`, `math` and `buffer` libraries
//!   are loaded — no `os`, `io`, `debug`, `package`;
//! * `require`, `loadstring`, `load`, `dofile`, `loadfile`, `getfenv`, `setfenv`,
//!   `collectgarbage` and `print` are removed (`print` is replaced by `sd.log.info`);
//! * Luau's own sandbox mode (`Lua::sandbox(true)`): read-only globals and libraries;
//! * only text chunks are accepted (no precompiled bytecode);
//! * every entry into Lua has a wall-clock budget enforced by the Luau interrupt callback;
//!   the heap is capped by `set_memory_limit`. Exceeding either is fatal for the plugin
//!   (state `Failed`, alert) — a runaway script never blocks the show (§8.7);
//! * all host functionality goes through the `sd` table, which checks capabilities.
//!
//! The script thread is never a real-time thread; it talks to the host via channels.

use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use mlua::{
    ChunkMode, DeserializeOptions, Function, Lua, LuaOptions, LuaSerdeExt, SerializeOptions,
    StdLib, Table, Value as LuaValue, Variadic, VmState,
};
use sd_plugin_api::rpc::{CueKindDecl, LogLevel, QueryParams};
use sd_plugin_api::{Capability, manifest::Entry};
use serde_json::{Value, json};

use crate::config::ScriptLimits;
use crate::context::PluginContext;
use crate::instance::HostMsg;
use crate::state::PluginState;

/// Globals removed before the script runs.
const REMOVED_GLOBALS: [&str; 14] = [
    "os",
    "io",
    "debug",
    "package",
    "require",
    "loadstring",
    "load",
    "dofile",
    "loadfile",
    "getfenv",
    "setfenv",
    "collectgarbage",
    "module",
    "print",
];

struct Guard {
    deadline: Cell<Option<Instant>>,
    tripped: Cell<bool>,
}

#[derive(Default)]
struct KindHandlers {
    start: Option<Function>,
    stop: Option<Function>,
    pause: Option<Function>,
    resume: Option<Function>,
    arm: Option<Function>,
}

#[derive(Default)]
struct ScriptState {
    track_analyzer: Option<Function>,
    kinds: HashMap<String, KindHandlers>,
    handlers: Vec<(String, Function)>,
    timers: BinaryHeap<Reverse<(Instant, u64)>>,
    timer_fns: HashMap<u64, Function>,
    next_timer: u64,
}

/// Fatal error: the plugin must be stopped.
struct Fatal(String);

fn is_memory_error(e: &mlua::Error) -> bool {
    match e {
        mlua::Error::MemoryError(_) => true,
        mlua::Error::CallbackError { cause, .. } => is_memory_error(cause),
        mlua::Error::WithContext { cause, .. } => is_memory_error(cause),
        _ => false,
    }
}

fn rt_err(msg: impl Into<String>) -> mlua::Error {
    mlua::Error::RuntimeError(msg.into())
}

fn to_lua(lua: &Lua, v: &Value) -> mlua::Result<LuaValue> {
    lua.to_value_with(
        v,
        SerializeOptions::new()
            .serialize_none_to_null(false)
            .serialize_unit_to_null(false)
            .set_array_metatable(false),
    )
}

fn from_lua(lua: &Lua, v: LuaValue) -> mlua::Result<Value> {
    lua.from_value_with(v, DeserializeOptions::new().deny_recursive_tables(true))
}

struct Runner<'a> {
    lua: Lua,
    ctx: &'a Arc<PluginContext>,
    limits: &'a ScriptLimits,
    guard: Rc<Guard>,
    state: Rc<RefCell<ScriptState>>,
}

/// Thread body. Never panics outward; failures mark the plugin `Failed`.
pub(crate) fn run(ctx: Arc<PluginContext>, limits: ScriptLimits, rx: Receiver<HostMsg>) {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Runner::new(&ctx, &limits).and_then(|mut r| r.main(&rx))
    }));
    match res {
        Ok(Ok(())) => {}
        Ok(Err(Fatal(reason))) => ctx.fail(&reason),
        Err(_) => ctx.fail("script runtime panicked"),
    }
}

impl<'a> Runner<'a> {
    fn new(ctx: &'a Arc<PluginContext>, limits: &'a ScriptLimits) -> Result<Self, Fatal> {
        let libs = StdLib::COROUTINE
            | StdLib::TABLE
            | StdLib::STRING
            | StdLib::UTF8
            | StdLib::BIT
            | StdLib::MATH
            | StdLib::BUFFER;
        let lua = Lua::new_with(libs, LuaOptions::default())
            .map_err(|e| Fatal(format!("cannot create Lua state: {e}")))?;
        lua.set_memory_limit(limits.memory_bytes)
            .map_err(|e| Fatal(format!("cannot set memory limit: {e}")))?;
        let guard = Rc::new(Guard {
            deadline: Cell::new(None),
            tripped: Cell::new(false),
        });
        let g = Rc::clone(&guard);
        lua.set_interrupt(move |_| {
            if let Some(d) = g.deadline.get() {
                if g.tripped.get() || Instant::now() >= d {
                    g.tripped.set(true);
                    return Err(rt_err("time limit exceeded"));
                }
            }
            Ok(VmState::Continue)
        });
        Ok(Self {
            lua,
            ctx,
            limits,
            guard,
            state: Rc::new(RefCell::new(ScriptState::default())),
        })
    }

    /// Runs `f` with a time budget. `Err(Fatal)` for runaway / out-of-memory scripts,
    /// `Ok(Err(msg))` for ordinary script errors.
    fn guarded<R>(
        &self,
        budget: Duration,
        f: impl FnOnce() -> mlua::Result<R>,
    ) -> Result<Result<R, String>, Fatal> {
        self.guard.deadline.set(Some(Instant::now() + budget));
        let r = f();
        self.guard.deadline.set(None);
        if self.guard.tripped.get() {
            return Err(Fatal(format!(
                "script exceeded its time budget of {} ms (endless loop?) and was stopped",
                budget.as_millis()
            )));
        }
        match r {
            Ok(v) => Ok(Ok(v)),
            Err(e) if is_memory_error(&e) => Err(Fatal(format!(
                "script exceeded its memory limit of {} MiB and was stopped",
                self.limits.memory_bytes / (1024 * 1024)
            ))),
            Err(e) => Ok(Err(e.to_string())),
        }
    }

    fn main(&mut self, rx: &Receiver<HostMsg>) -> Result<(), Fatal> {
        let Some(Entry::Path(entry)) = self.ctx.manifest.plugin.entry.clone() else {
            return Err(Fatal("script plugin has no entry".into()));
        };
        let path = self.ctx.root.join(&entry);
        let meta =
            std::fs::metadata(&path).map_err(|e| Fatal(format!("cannot read {entry}: {e}")))?;
        if meta.len() > self.limits.max_source_bytes as u64 {
            return Err(Fatal(format!("{entry} is larger than the allowed size")));
        }
        let src = std::fs::read(&path).map_err(|e| Fatal(format!("cannot read {entry}: {e}")))?;

        let sd = self
            .build_api()
            .map_err(|e| Fatal(format!("cannot build sd API: {e}")))?;
        self.lock_down(&sd)
            .map_err(|e| Fatal(format!("cannot set up sandbox: {e}")))?;

        let name = format!("@{}/{}", self.ctx.id, entry);
        let lua = &self.lua;
        let loaded = self.guarded(self.limits.load_budget, || {
            lua.load(&src[..])
                .set_name(name)
                .set_mode(ChunkMode::Text)
                .call::<()>(sd.clone())
        })?;
        if let Err(msg) = loaded {
            return Err(Fatal(format!("{entry} failed to load: {msg}")));
        }
        if self.ctx.state() == PluginState::Loading {
            self.ctx.set_state(PluginState::Active);
        }

        loop {
            let timeout = self
                .state
                .borrow()
                .timers
                .peek()
                .map(|Reverse((at, _))| at.saturating_duration_since(Instant::now()))
                .unwrap_or(Duration::from_secs(3600));
            match rx.recv_timeout(timeout) {
                Ok(HostMsg::Shutdown) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Ok(msg) => self.handle(msg)?,
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.fire_timers()?;
        }
    }

    fn lock_down(&self, sd: &Table) -> mlua::Result<()> {
        let g = self.lua.globals();
        for name in REMOVED_GLOBALS {
            g.raw_set(name, LuaValue::Nil)?;
        }
        // `print` → sd.log.info
        let log: Table = sd.get("log")?;
        let info: Function = log.get("info")?;
        g.raw_set("print", info)?;
        g.raw_set("sd", sd.clone())?;
        sd.set_readonly(true);
        log.set_readonly(true);
        for sub in ["timer", "settings", "cue"] {
            let t: Table = sd.get(sub)?;
            t.set_readonly(true);
        }
        self.lua.sandbox(true)
    }

    fn build_api(&self) -> mlua::Result<Table> {
        let lua = &self.lua;
        let sd = lua.create_table()?;
        sd.set("plugin_id", self.ctx.id.clone())?;
        sd.set("api_version", sd_plugin_api::API_VERSION)?;
        let state = Rc::clone(&self.state);
        sd.set(
            "register_track_analyzer",
            lua.create_function(move |_, f: Function| {
                state.borrow_mut().track_analyzer = Some(f);
                Ok(())
            })?,
        )?;

        // sd.register_cue_kind{ id, title, start = fn, stop/pause/resume/arm = fn, schema = {} }
        {
            let ctx = Arc::clone(self.ctx);
            let st = Rc::clone(&self.state);
            sd.set(
                "register_cue_kind",
                lua.create_function(move |lua, t: Table| {
                    let id: String = t.get("id")?;
                    let title: Option<String> = t.get("title")?;
                    let start: Option<Function> = t.get("start")?;
                    let start = start
                        .ok_or_else(|| rt_err("register_cue_kind: `start` function is required"))?;
                    let schema: LuaValue = t.get("schema")?;
                    let schema = if schema.is_nil() {
                        None
                    } else {
                        Some(from_lua(lua, schema)?)
                    };
                    ctx.register_cue_kind(&CueKindDecl {
                        title: title.unwrap_or_else(|| id.clone()),
                        id: id.clone(),
                        schema,
                    })
                    .map_err(|e| rt_err(format!("register_cue_kind: {}", e.message)))?;
                    let h = KindHandlers {
                        start: Some(start),
                        stop: t.get("stop")?,
                        pause: t.get("pause")?,
                        resume: t.get("resume")?,
                        arm: t.get("arm")?,
                    };
                    st.borrow_mut().kinds.insert(id, h);
                    Ok(())
                })?,
            )?;
        }

        // sd.on(topic, fn)
        {
            let ctx = Arc::clone(self.ctx);
            let st = Rc::clone(&self.state);
            sd.set(
                "on",
                lua.create_function(move |_, (topic, f): (String, Function)| {
                    let local = topic == "settings.changed" || topic == "ui.event";
                    if !local {
                        ctx.subscribe(std::slice::from_ref(&topic))
                            .map_err(|e| rt_err(format!("sd.on(`{topic}`): {}", e.message)))?;
                    }
                    let mut s = st.borrow_mut();
                    if s.handlers.len() >= 256 {
                        return Err(rt_err("too many event handlers"));
                    }
                    s.handlers.push((topic, f));
                    Ok(())
                })?,
            )?;
        }

        // sd.log.{debug,info,warn,error}(...)
        {
            let log = lua.create_table()?;
            for (name, level) in [
                ("debug", LogLevel::Debug),
                ("info", LogLevel::Info),
                ("warn", LogLevel::Warn),
                ("error", LogLevel::Error),
            ] {
                let ctx = Arc::clone(self.ctx);
                log.set(
                    name,
                    lua.create_function(move |_, args: Variadic<LuaValue>| {
                        if !ctx.allow_message() {
                            return Ok(());
                        }
                        let parts: Vec<String> = args
                            .iter()
                            .map(|v| v.to_string().unwrap_or_else(|_| "?".into()))
                            .collect();
                        ctx.log(level, parts.join(" "));
                        Ok(())
                    })?,
                )?;
            }
            sd.set("log", log)?;
        }

        // sd.command(payload) → true | false, message
        {
            let ctx = Arc::clone(self.ctx);
            sd.set(
                "command",
                lua.create_function(move |lua, v: LuaValue| {
                    if !ctx.allow_message() {
                        return Ok((false, Some("rate limited".to_owned())));
                    }
                    let json = from_lua(lua, v)?;
                    match ctx.command(json) {
                        Ok(_) => Ok((true, None)),
                        Err(e) => Ok((false, Some(e.message))),
                    }
                })?,
            )?;
        }

        // sd.query(what, args?) → value | nil, message
        {
            let ctx = Arc::clone(self.ctx);
            sd.set(
                "query",
                lua.create_function(move |lua, (what, args): (String, LuaValue)| {
                    let args = if args.is_nil() {
                        Value::Null
                    } else {
                        from_lua(lua, args)?
                    };
                    match ctx.query(&QueryParams { what, args }) {
                        Ok(v) => Ok((to_lua(lua, &v)?, None)),
                        Err(e) => Ok((LuaValue::Nil, Some(e.message))),
                    }
                })?,
            )?;
        }

        // sd.timer.after(ms, fn) → id ; sd.timer.cancel(id)
        {
            let timer = lua.create_table()?;
            let ctx = Arc::clone(self.ctx);
            let st = Rc::clone(&self.state);
            let max = self.limits.max_timers;
            timer.set(
                "after",
                lua.create_function(move |_, (ms, f): (f64, Function)| {
                    if !ctx.caps.allows(Capability::Timer) {
                        return Err(rt_err("sd.timer: capability `timer` is not granted"));
                    }
                    if !ms.is_finite() || ms < 0.0 {
                        return Err(rt_err("sd.timer.after: bad delay"));
                    }
                    let ms = ms.min(24.0 * 3600.0 * 1000.0);
                    let mut s = st.borrow_mut();
                    if s.timer_fns.len() >= max {
                        return Err(rt_err("sd.timer.after: too many pending timers"));
                    }
                    s.next_timer += 1;
                    let id = s.next_timer;
                    let at = Instant::now() + Duration::from_micros((ms * 1000.0) as u64);
                    s.timers.push(Reverse((at, id)));
                    s.timer_fns.insert(id, f);
                    Ok(id)
                })?,
            )?;
            let st = Rc::clone(&self.state);
            timer.set(
                "cancel",
                lua.create_function(move |_, id: u64| {
                    Ok(st.borrow_mut().timer_fns.remove(&id).is_some())
                })?,
            )?;
            sd.set("timer", timer)?;
        }

        // sd.settings.get(key?) / sd.settings.set(key, value)
        {
            let settings = lua.create_table()?;
            let ctx = Arc::clone(self.ctx);
            settings.set(
                "get",
                lua.create_function(move |lua, key: Option<String>| {
                    to_lua(lua, &ctx.settings_get(key.as_deref()))
                })?,
            )?;
            let ctx = Arc::clone(self.ctx);
            settings.set(
                "set",
                lua.create_function(move |lua, (key, value): (LuaValue, LuaValue)| {
                    let (key, value) = match (&key, &value) {
                        (LuaValue::String(k), _) => (Some(k.to_str()?.to_string()), value),
                        (LuaValue::Table(_), LuaValue::Nil) => (None, key),
                        _ => return Err(rt_err("sd.settings.set(key, value) or set(table)")),
                    };
                    let value = from_lua(lua, value)?;
                    match ctx.settings_set(key.as_deref(), value) {
                        Ok(()) => Ok((true, None)),
                        Err(e) => Ok((false, Some(e.message))),
                    }
                })?,
            )?;
            sd.set("settings", settings)?;
        }

        // sd.cue.finished(id) / failed(id, reason) / progress(id, p, msg?)
        {
            let cue = lua.create_table()?;
            let ctx = Arc::clone(self.ctx);
            cue.set(
                "finished",
                lua.create_function(move |_, id: String| Ok(ctx.cue_finished(&id)))?,
            )?;
            let ctx = Arc::clone(self.ctx);
            cue.set(
                "failed",
                lua.create_function(move |_, (id, reason): (String, Option<String>)| {
                    Ok(ctx.cue_failed(&id, reason.as_deref().unwrap_or("failed")))
                })?,
            )?;
            let ctx = Arc::clone(self.ctx);
            cue.set(
                "progress",
                lua.create_function(move |_, (id, p, msg): (String, f32, Option<String>)| {
                    Ok(ctx.cue_progress(&id, p, msg))
                })?,
            )?;
            sd.set("cue", cue)?;
        }

        Ok(sd)
    }

    fn cue_table(&self, cue_id: &str, kind: &str, params: &Value) -> mlua::Result<LuaValue> {
        to_lua(
            &self.lua,
            &json!({"id": cue_id, "cue_id": cue_id, "kind": kind, "params": params}),
        )
    }

    fn handle(&mut self, msg: HostMsg) -> Result<(), Fatal> {
        let budget = self.limits.call_budget;
        match msg {
            HostMsg::TrackAnalysis(features, reply) => {
                if let Some(f) = self.state.borrow().track_analyzer.clone() {
                    let result = self.guarded(budget, || {
                        let t: Table = f.call(self.lua.to_value(&features)?)?;
                        let mut out = Vec::with_capacity(features.len());
                        for i in 1..=features.len() {
                            let pair: Table = t.raw_get(i)?;
                            out.push([
                                pair.raw_get::<u8>(1)?,
                                pair.raw_get::<u8>(2)?,
                                pair.raw_get::<Option<u8>>(3)?.unwrap_or(0),
                            ]);
                        }
                        Ok(out)
                    })?;
                    match result {
                        Ok(out) => {
                            let _ = reply.send(out);
                        }
                        Err(msg) => self
                            .ctx
                            .log(LogLevel::Warn, format!("track analysis failed: {msg}")),
                    }
                }
            }
            HostMsg::CueStart(p) => {
                let f = self
                    .state
                    .borrow()
                    .kinds
                    .get(&p.kind)
                    .and_then(|h| h.start.clone());
                if !self.ctx.is_running(&p.cue_id) {
                    return Ok(()); // stopped before we got to it
                }
                let Some(f) = f else {
                    self.ctx
                        .cue_failed(&p.cue_id, &format!("unknown cue kind `{}`", p.kind));
                    return Ok(());
                };
                let tbl = match self.cue_table(&p.cue_id, &p.kind, &p.params) {
                    Ok(t) => t,
                    Err(e) => {
                        self.ctx.cue_failed(&p.cue_id, &e.to_string());
                        return Ok(());
                    }
                };
                match self.guarded(budget, || f.call::<LuaValue>(tbl)) {
                    Err(fatal) => {
                        self.ctx.cue_failed(&p.cue_id, &fatal.0);
                        return Err(fatal);
                    }
                    Ok(Err(msg)) => {
                        self.ctx.cue_failed(&p.cue_id, &msg);
                    }
                    Ok(Ok(v)) => {
                        let s = v.as_string().map(|s| s.to_string_lossy());
                        match (v.is_nil(), s.as_deref()) {
                            (true, _) | (_, Some("finished")) => {
                                self.ctx.cue_finished(&p.cue_id);
                            }
                            (_, Some("running")) => self.ctx.cue_running(&p.cue_id),
                            (_, Some("failed")) => {
                                self.ctx
                                    .cue_failed(&p.cue_id, "cue handler reported failure");
                            }
                            _ => {
                                self.ctx.cue_failed(
                                    &p.cue_id,
                                    "start() must return \"finished\", \"running\" or nil",
                                );
                            }
                        }
                    }
                }
            }
            HostMsg::CueArm(p) => {
                let f = self
                    .state
                    .borrow()
                    .kinds
                    .get(&p.kind)
                    .and_then(|h| h.arm.clone());
                if let (Some(f), Ok(tbl)) = (f, self.cue_table(&p.cue_id, &p.kind, &p.params)) {
                    if let Err(msg) = self.guarded(budget, || f.call::<()>(tbl))? {
                        self.ctx.log(LogLevel::Warn, format!("arm failed: {msg}"));
                    }
                }
            }
            HostMsg::CueStop { cue_id, kind } => {
                self.ctx.forget_cue(&cue_id);
                self.control(&cue_id, &kind, |h| h.stop.clone())?;
            }
            HostMsg::CuePause { cue_id, kind } => {
                self.control(&cue_id, &kind, |h| h.pause.clone())?;
            }
            HostMsg::CueResume { cue_id, kind } => {
                self.control(&cue_id, &kind, |h| h.resume.clone())?;
            }
            HostMsg::Event(e) => {
                let fns: Vec<Function> = self
                    .state
                    .borrow()
                    .handlers
                    .iter()
                    .filter(|(t, _)| sd_plugin_api::rpc::topic_matches(t, &e.topic))
                    .map(|(_, f)| f.clone())
                    .collect();
                for f in fns {
                    let data = match to_lua(&self.lua, &e.data) {
                        Ok(d) => d,
                        Err(_) => continue,
                    };
                    if let Err(msg) = self.guarded(budget, || f.call::<()>(data))? {
                        self.ctx.log(
                            LogLevel::Warn,
                            format!("handler for {} failed: {msg}", e.topic),
                        );
                    }
                }
            }
            HostMsg::UiEvent(u) => {
                let data = serde_json::to_value(&u).unwrap_or(Value::Null);
                self.dispatch_local("ui.event", &data)?;
            }
            HostMsg::SettingsChanged(v) => {
                self.ctx.replace_settings(v.clone());
                self.dispatch_local("settings.changed", &v)?;
            }
            HostMsg::TriggerArm(_) | HostMsg::TriggerDisarm(_) => {}
            HostMsg::Shutdown => {}
        }
        Ok(())
    }

    fn control(
        &self,
        cue_id: &str,
        kind: &str,
        select: impl Fn(&KindHandlers) -> Option<Function>,
    ) -> Result<(), Fatal> {
        let f = self.state.borrow().kinds.get(kind).and_then(&select);
        if let (Some(f), Ok(tbl)) = (f, self.cue_table(cue_id, kind, &Value::Null)) {
            if let Err(msg) = self.guarded(self.limits.call_budget, || f.call::<()>(tbl))? {
                self.ctx
                    .log(LogLevel::Warn, format!("cue control failed: {msg}"));
            }
        }
        Ok(())
    }

    fn dispatch_local(&self, topic: &str, data: &Value) -> Result<(), Fatal> {
        let fns: Vec<Function> = self
            .state
            .borrow()
            .handlers
            .iter()
            .filter(|(t, _)| t == topic)
            .map(|(_, f)| f.clone())
            .collect();
        for f in fns {
            let Ok(d) = to_lua(&self.lua, data) else {
                continue;
            };
            if let Err(msg) = self.guarded(self.limits.call_budget, || f.call::<()>(d))? {
                self.ctx
                    .log(LogLevel::Warn, format!("handler for {topic} failed: {msg}"));
            }
        }
        Ok(())
    }

    fn fire_timers(&self) -> Result<(), Fatal> {
        loop {
            let due = {
                let mut s = self.state.borrow_mut();
                match s.timers.peek() {
                    Some(Reverse((at, _))) if *at <= Instant::now() => {
                        let id = s.timers.pop().map(|Reverse((_, id))| id);
                        id.and_then(|id| s.timer_fns.remove(&id))
                    }
                    _ => return Ok(()),
                }
            };
            if let Some(f) = due {
                if let Err(msg) = self.guarded(self.limits.call_budget, || f.call::<()>(()))? {
                    self.ctx.log(LogLevel::Warn, format!("timer failed: {msg}"));
                }
            }
        }
    }
}
