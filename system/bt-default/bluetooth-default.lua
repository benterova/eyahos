-- A Bluetooth speaker or headphone that connects gets the sound, as on a phone. WirePlumber keeps the output chosen before,
-- so the sound goes back there when it disconnects. Another output can still be chosen by hand meanwhile.
log = Log.open_topic ("s-bluetooth-default")

SimpleEventHook {
  name = "tablet/bluetooth-default",
  interests = {
    EventInterest {
      Constraint { "event.type", "=", "node-added" },
      Constraint { "media.class", "=", "Audio/Sink", type = "pw-global" },
      Constraint { "node.name", "#", "bluez_output.*", type = "pw-global" },
    },
  },
  execute = function (event)
    local name = event:get_subject ().properties ["node.name"]
    local metadata = event:get_source ():call ("get-object-manager", "metadata"):lookup {
      Constraint { "metadata.name", "=", "default" },
    }
    if name and metadata then
      log:info ("sound goes to " .. name)
      metadata:set (0, "default.configured.audio.sink", "Spa:String:JSON", Json.Object { ["name"] = name }:to_string ())
    end
  end
}:register ()
