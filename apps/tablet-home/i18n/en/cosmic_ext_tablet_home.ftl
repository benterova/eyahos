# The date below the clock. { $weekday }, { $day } and { $month } come from the entries further down.
date = { $weekday }, { $day } { $month }
weekday = { $number ->
    [1] Monday
    [2] Tuesday
    [3] Wednesday
    [4] Thursday
    [5] Friday
    [6] Saturday
   *[7] Sunday
}
month = { $number ->
    [1] January
    [2] February
    [3] March
    [4] April
    [5] May
    [6] June
    [7] July
    [8] August
    [9] September
    [10] October
    [11] November
   *[12] December
}
battery = { $percent } %
battery-charging = { $percent } %, charging
more-notices = Notifications from { $count ->
    [one] 1 more app
   *[other] { $count } more apps
}
now = now
minutes = { $count } min
hours = { $count } h
opening = Opening…
search = Search apps
nothing-found = No app matches “{ $query }”
empty-home = Hold here to choose your apps

new-app = New app
add = Add to home
downloaded = Download finished
storage = Storage connected

new-window = New window
close = Close
close-all = Close all
pin = Add to home
unpin = Remove from home
home-full = Home is full
rename = Rename
reorder = Reorder
hide = Hide
show = Show again
done = Done

edit-home = Edit home
wallpaper = Wallpaper
settings = Home settings
left-handed = Left-handed
show-notifications = Notifications
show-media = Now playing
show-windows = Open apps

# The card of an application
card-notifications = Notifications
card-home = On the home screen
card-dock = Keep in the dock
sound-later = Counts from the next time it plays
sound-also = For everything in { $name }, also { $names }
sound-shared = Sound is shared with { $name }
sound-shared-open = Set the volume of { $name } for all of them
status-plays = Plays sound
status-open = Open
status-background = Runs in the background
status-off = Not running
status-part = Runs inside { $name }
status-memory = { $megabytes } MB of memory
quit = Quit
force-quit = Force quit
force-quit-sure = Tap again to end it
