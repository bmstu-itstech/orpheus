-- hello-lua: the Appendix B.3 example. The host passes the `sd` API table as the chunk
-- argument (it is also available as the global `sd`).
local sd = ...

sd.register_cue_kind({
  id    = "demo.say",
  title = "Log a message",
  -- Inline schema for the auto-generated inspector (PLG-23).
  schema = {
    type = "object",
    properties = { text = { type = "string", title = "Message" } },
  },
  -- Called when the cue fires. Return "finished" (or nil) when done, "running" if the cue
  -- finishes later via sd.cue.finished(cue.id).
  start = function(cue)
    sd.log.info(cue.params.text or "Hello from Orpheus!")
    return "finished"
  end,
})

-- Cue lifecycle topics need no capability.
sd.on("cue.finished", function(e)
  sd.log.debug("cue finished: " .. e.cue_id)
end)
