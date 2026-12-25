# Default settings of the desktop. Sourced by scripts/package-desktop.sh; c <component> <key> <value>.
# shellcheck shell=bash disable=SC2154
c com.system76.CosmicComp tablet_mode true
c com.system76.CosmicComp active_hint false
c com.system76.CosmicComp autotile false
c com.system76.CosmicComp cursor_shake_to_find false
# The dock of desktop mode
c com.system76.CosmicAppList favorites '["brave-browser", "firefox-esr", "com.system76.CosmicFiles", "com.system76.CosmicTerm", "com.system76.CosmicStore", "com.system76.CosmicSettings"]'
c com.system76.CosmicComp touch_edge_swipes '(enabled: true, zone: 16, distance: 60, top: Spawn("cosmic-ext-tablet-shade"), bottom: Home, bottom_hold: WorkspaceOverview, left: Back, right: Back)'
c com.system76.CosmicAppLibrary tablet_mode true
c com.system76.CosmicWorkspaces tablet_mode true
c com.system76.CosmicGreeter tablet_mode true
c io.github.cosmic_ext.Tablet auto_rotate true
c com.system76.CosmicTk show_minimize false
c com.system76.CosmicTk show_maximize false
c com.system76.CosmicPanel entries '["Panel"]'
c com.system76.CosmicPanel.Panel plugins_wings 'Some((["com.system76.CosmicAppletTime"], ["io.github.cosmic_ext.TabletCall", "io.github.cosmic_ext.TabletShade", "com.system76.CosmicAppletStatusArea", "com.system76.CosmicAppletNetwork", "com.system76.CosmicAppletBattery"]))'
c com.system76.CosmicPanel.Panel plugins_center 'Some([])'
# 48x40 buttons for a finger. The default is 40x32. Larger sizes also enlarge the text of the clock.
c com.system76.CosmicPanel.Panel size 'S'
c com.system76.CosmicIdle screen_off_time 'Some(300000)'
c com.system76.CosmicIdle suspend_on_battery_time 'Some(600000)'
c com.system76.CosmicIdle suspend_on_ac_time None
for m in "" .Dark .Light; do c com.system76.CosmicBackground$m all "(output: \"all\", source: Path(\"/usr/share/backgrounds/eyahos/tablet.png\"), filter_by_theme: $([ "$m" ] && echo false || echo true), rotation_frequency: 3600, transition_duration: 500, filter_method: Lanczos, scaling_mode: Zoom, sampling_method: Alphanumeric)"; done
# No frosted glass. The compositor redraws the blur for every frame of whatever is on screen: about 10 passes instead of one, even
# behind the opaque top bar. Measured with 1080p video: 45 % of a core with it, 18 % without. It also blurred video below its window.
for m in Dark Light; do for k in windows panel system_interface applets; do printf false > "$P/usr/share/cosmic/com.system76.CosmicTheme.$m/v1/frosted_$k"; done; done
c com.system76.CosmicAppletBattery show_percentage true
