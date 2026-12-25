name := 'cosmic-ext-tablet-shade'
appid := 'io.github.cosmic_ext.TabletShade'
rootdir := ''
prefix := '/usr'
target := env('CARGO_TARGET_DIR', 'target') / 'release'

default:
    cargo build --release --locked

install:
    install -Dm0755 {{target / name}} {{rootdir + prefix}}/bin/{{name}}
    install -Dm0644 data/{{appid}}.desktop {{rootdir + prefix}}/share/applications/{{appid}}.desktop
