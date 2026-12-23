name := 'cosmic-ext-tablet-home'
appid := 'io.github.cosmic_ext.TabletHome'
rootdir := ''
prefix := '/usr'
target := env('CARGO_TARGET_DIR', 'target') / 'release'

default:
    cargo build --release --locked

install:
    install -Dm0755 {{target / name}} {{rootdir + prefix}}/bin/{{name}}
    install -Dm0644 data/{{appid}}.desktop {{rootdir + prefix}}/share/applications/{{appid}}.desktop
    install -Dm0644 data/icons/{{appid}}.svg {{rootdir + prefix}}/share/icons/hicolor/scalable/apps/{{appid}}.svg
    install -Dm0644 data/{{name}}.service {{rootdir + prefix}}/lib/systemd/user/{{name}}.service
    install -Dm0644 -t {{rootdir + prefix}}/share/cosmic/{{appid}}/v1 data/config/*
