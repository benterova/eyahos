-- Plugged-in headphones replace the built-in speakers as output, also when the speakers were chosen by hand, which
-- WirePlumber would otherwise keep. A chosen Bluetooth or USB output stays. Unplugged headphones are not in the list
-- of available nodes, so then WirePlumber's own choice stands.
-- Goes in /usr/share/wireplumber/scripts/

local SPEAKERS = {
  ["tablet_speakers"] = true,
  ["alsa_output.platform-sound.HiFi__Speaker__sink"] = true,
}

SimpleEventHook {
  name = "default-nodes/tablet-headphones",
  after = { "default-nodes/find-best-default-node", "default-nodes/find-selected-default-node",
            "default-nodes/find-stored-default-node" },
  before = "default-nodes/apply-default-node",
  interests = {
    EventInterest {
      Constraint { "event.type", "=", "select-default-node" },
      Constraint { "default-node.type", "=", "audio.sink" },
    },
  },
  execute = function (event)
    local nodes = event:get_data ("available-nodes")
    nodes = nodes and nodes:parse ()
    if not nodes or not SPEAKERS [event:get_data ("selected-node")] then
      return
    end
    for _, node in ipairs (nodes) do
      local name = node ["node.name"] or ""
      if name:find ("alsa_output.platform-sound.", 1, true) and name:find ("Headphones", 1, true) then
        event:set_data ("selected-node", name)
        return
      end
    end
  end
}:register ()
