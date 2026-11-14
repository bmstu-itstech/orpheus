-- Quiz Timer Plugin for Orpheus
-- Renders a customizable vector countdown overlay layer for quizzes, games, and presentations.
local sd = ...

sd.register_cue_kind({
  id    = "quiz.timer",
  title = "Quiz Timer",
  schema_path = "schemas/quiz-timer.json",
  start = function(cue)
    local p = cue.params or {}
    local duration = p.duration_sec or 30
    local screen = p.screen or "Main"
    local layer = p.layer or "2"
    local font_style = p.font_style or "digital"
    local text_color = p.text_color or "#ffcc00"
    local show_bg = p.show_bg ~= false
    local bg_color = p.bg_color or "#181824ee"

    sd.log.info(string.format(
      "[QuizTimer] Starting %ds timer on screen '%s', layer %s (font: %s, color: %s, bg: %s)",
      duration, screen, layer, font_style, text_color, show_bg and bg_color or "none"
    ))

    -- The native rendering and rasterization tick loop is handled by sd-engine's
    -- quiz_timer vector digit renderer (crates/sd-engine/src/quiz_timer.rs).
    return "running"
  end,
  stop = function(cue)
    sd.log.info("[QuizTimer] Stopped timer cue " .. tostring(cue.id))
    return "finished"
  end,
})

sd.on("cue.finished", function(e)
  if e.kind == "quiz.timer" then
    sd.log.info("[QuizTimer] Countdown finished for cue " .. tostring(e.cue_id))
  end
end)
