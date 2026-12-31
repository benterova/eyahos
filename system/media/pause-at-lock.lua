-- mpv has no media control on this tablet, so the lock screen cannot pause it. This pauses a video when the session
-- locks. Music goes on, and nothing starts again by itself. Belongs in /etc/mpv/scripts/.
-- While the session is locked, the lock screen keeps a file cosmic-greeter-<session>.lock in the runtime folder.
local utils = require("mp.utils")
local folder = os.getenv("XDG_RUNTIME_DIR")
if not folder then return end

local function locks()
    local found = {}
    for _, name in ipairs(utils.readdir(folder, "files") or {}) do
        if name:match("^cosmic%-greeter%-.*%.lock$") then found[name] = true end
    end
    return found
end

local before = locks()
mp.add_periodic_timer(1, function()
    local now = locks()
    local locked = false
    for name in pairs(now) do locked = locked or not before[name] end
    before = now
    local picture = mp.get_property_native("current-tracks/video")
    if locked and picture and not picture.albumart then mp.set_property_native("pause", true) end
end)
