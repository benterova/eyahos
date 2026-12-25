app = Tailscale

# States
off = Off
connecting = Connecting
connected = Connected
connected-as = Connected as { $tailnet }
needs-login = Sign-in needed
needs-approval = Waiting for approval
not-running = Service not running
no-access = No access to the service
in-use = In use by another person
off-title = Tailscale is off
connect = Connect
off-note = Your other devices cannot reach this tablet.
connecting-note = This takes a few seconds. It needs an internet connection.
exit-node-note = All traffic goes through { $name }
exit-node-offline-note = The exit node { $name } is offline, so there is no internet. Choose another one or none.
exit-node-gone-note = The chosen exit node is gone, so there may be no internet. Choose another one or none.

# Tile in the shade
tile-exit-node = Exit node: { $name }
tile-exit-node-gone = Exit node missing

# Sign-in
login-title = Sign in to Tailscale
login-body = Use the browser of this tablet, or scan a code with your phone and sign in there.
login-here = Sign in on this tablet
login-phone = Show code for the phone
login-wait = Getting the sign-in link…
login-slow = No sign-in link yet. Check that the tablet has an internet connection, then try again.
login-scan = Scan this code with your phone, or open the page here. This window notices when you are done.
login-open = Open in the browser
login-copy = Copy link
login-bad-link = The service sent a sign-in link that is not a web address. It was not opened.
login-done = Signed in
approval-title = An administrator has to approve this tablet
approval-body = This network checks new devices. Once somebody has approved this tablet in the admin console, it connects by itself.
logout = Sign out
logout-title = Sign out of Tailscale?
logout-body = This tablet leaves the network and disconnects. Signing in again needs the browser or your phone.
logout-operator = Before the next sign-in, the tablet asks for your password or PIN, because the permission to change Tailscale belongs to the account.
cancel = Cancel

# Problems
daemon-title = The Tailscale service is not running
daemon-body = This page continues by itself as soon as the service runs. To start it, run this in a terminal:
access-title = This user may not change Tailscale
access-body = You can look at everything, but changes need permission. The tablet asks for your password or PIN once.
access-allow = Allow this tablet's user to manage Tailscale
access-command = If that does not work, run this in a terminal:
access-failed = The permission was not given
access-short = Changes are not allowed yet
access-show = Show how
socket-body = The service runs, but this user may not talk to it. Check the permissions of /run/tailscale.
in-use-body = Another user of this tablet is using Tailscale. That person has to disconnect first.
copy-command = Copy command
failed = That did not work: { $reason }
failed-timeout = Tailscale did not answer. Try again.
warning = Tailscale reports: { $text }

# This device
this-device = This tablet
copied = Copied { $text }

# Devices
devices = Devices
devices-online = { $online } of { $total } online
search = Search devices
no-devices = No other devices in this network yet
no-match = No device matches this search
online = Online
offline = Offline
expired = Sign-in has expired
seen-now = Last seen just now
seen-minutes = Last seen { $count } minutes ago
seen-hours = Last seen { $count } hours ago
seen-days = Last seen { $count } days ago
shared-by = Belongs to { $name }
copy-address = Copy address
copy-name = Copy name
ping = Ping
ping-note = Measures how long an answer takes
ping-running = Waiting for an answer…
ping-direct = { $ms } ms, direct connection
ping-relay = { $ms } ms, through the relay { $region }
ping-peer-relay = { $ms } ms, through another of your devices
ping-none = No answer
ssh = Open a terminal on it
ssh-note = SSH as
ssh-user = User name
ssh-bad-user = That is not a valid user name
ssh-closed = Connection closed. Press Enter to close the window.
browse = Open in the browser
browse-note = Opens the web page of the device, if it has one
send = Send a file
send-note = Arrives in the downloads or in the Tailscale app
send-unavailable = This device cannot receive files right now
send-choose = Choose files for { $name }
sending = Sending { $name }
sent = { $name } was sent
send-failed = { $name } was not sent
use-exit-node = Use as exit node
start-failed = { $program } could not be started

# Exit node
exit-node = Exit node
exit-node-body = Sends all internet traffic through another device, for example through your home connection.
exit-none = None
exit-none-note = Traffic goes straight to the internet
exit-suggested = Recommended
exit-own = Your devices
exit-mullvad = Mullvad VPN
exit-empty = No device in this network offers to be an exit node.
exit-cities = { $count } cities
lan-access = Allow local network access
lan-access-note = Printers and other devices nearby stay reachable while an exit node is used.

# Settings
settings = Settings
magic-dns = Use Tailscale names
magic-dns-note = MagicDNS: reach your devices by name instead of by address.
routes = Use shared networks
routes-note = Subnet routes: reach networks that other devices share, such as the one at home.
incoming = Allow incoming connections
incoming-note = When off, your other devices cannot connect to this tablet. It can still connect to them.

# Files
files = Files
files-body = Files that other devices send you with Taildrop wait in the Tailscale service until you save them.
files-target = They are saved to { $folder }.
files-none = No files are waiting
files-waiting = { $count } waiting
files-save = Save to downloads
files-saving = Saving…
files-saved = { $count ->
    [one] One file was saved to downloads
   *[other] { $count } files were saved to downloads
}
files-sending = Being sent

# Accounts
account = Account
accounts-body = Accounts that are signed in on this tablet. Only one is active at a time.
account-active = Active
account-operator = The permission to change Tailscale belongs to the account. After adding or changing the account, the tablet may ask for your password or PIN.
account-add = Add account
