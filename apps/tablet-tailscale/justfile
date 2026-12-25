name := 'cosmic-ext-tablet-tailscale'
appid := 'io.github.cosmic_ext.TabletTailscale'
rootdir := ''
prefix := '/usr'
target := env('CARGO_TARGET_DIR', 'target') / 'release'
icons := rootdir + prefix / 'share/icons/hicolor'

default:
    cargo build --release --locked

install:
    install -Dm0755 {{target / name}} {{rootdir + prefix}}/bin/{{name}}
    install -Dm0755 {{target / name}}-operator {{rootdir + prefix}}/libexec/{{name}}-operator
    install -Dm0644 data/polkit/{{appid}}.policy {{rootdir + prefix}}/share/polkit-1/actions/{{appid}}.policy
    install -Dm0644 data/{{appid}}.desktop {{rootdir + prefix}}/share/applications/{{appid}}.desktop
    install -Dm0644 -t {{icons}}/scalable/apps data/icons/scalable/apps/*.svg
    install -Dm0644 -t {{icons}}/symbolic/apps data/icons/symbolic/apps/*.svg
    install -Dm0644 -t {{rootdir + prefix}}/share/doc/{{name}} LICENSE NOTICE
