// SPDX-License-Identifier: GPL-3.0-only

//! Symbols of our own. Icon themes lack many of those that a player needs.

use cosmic::widget::icon;

macro_rules! symbols {
    ($($name:ident: $path:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Symbol { $($name,)* }

        impl Symbol {
            fn svg(self) -> &'static [u8] {
                match self {
                    $(Self::$name => concat!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"##, $path, "</svg>").as_bytes(),)*
                }
            }
        }
    };
}

symbols! {
    Add: r##"<path d="M12 5v14M5 12h14"/>"##,
    Alert: r##"<path d="M12 3.5 21.5 20h-19zM12 10v4.5M12 17.2v.1"/>"##,
    Back: r##"<path d="M15 5l-7 7 7 7"/>"##,
    Bookmark: r##"<path d="M7 4h10a1 1 0 0 1 1 1v15l-6-4.5L6 20V5a1 1 0 0 1 1-1z"/>"##,
    Check: r##"<path d="M5 12.5l4.5 4.5L19 7.5"/>"##,
    Circle: r##"<circle cx="12" cy="12" r="8.5"/>"##,
    Close: r##"<path d="M6 6l12 12M18 6L6 18"/>"##,
    Down: r##"<path d="M5 9l7 7 7-7"/>"##,
    Edit: r##"<path d="M4 20l1-4.5L16 4.500a2.100 2.100 0 0 1 3 0l.5.5a2.100 2.100 0 0 1 0 3L8.500 19z"/>"##,
    Eye: r##"<path d="M2.500 12S6 5.500 12 5.500 21.500 12 21.500 12 18 18.500 12 18.500 2.500 12 2.500 12z"/><circle cx="12" cy="12" r="2.800"/>"##,
    File: r##"<path d="M7 3.500h7l4.500 4.500v11.500a1 1 0 0 1-1 1h-10.500a1 1 0 0 1-1-1v-15a1 1 0 0 1 1-1zM14 3.500V8h4.500"/>"##,
    Folder: r##"<path d="M3.500 18V6.500a1 1 0 0 1 1-1H10l2 2.500h7.500a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1z"/>"##,
    Forward: r##"<path d="M12 4.200a8.300 8.300 0 1 0 8.300 8.300"/><path d="M11.500 1l3.800 3.200-3.800 3.300z" fill="#000" stroke-width="1"/>"##,
    Gear: r##"<path d="M4 7h9M19 7h1M4 17h1M11 17h9"/><circle cx="16" cy="7" r="2.600"/><circle cx="8" cy="17" r="2.600"/>"##,
    Headphones: r##"<path d="M4 15v-2.500a8 8 0 0 1 16 0V15"/><path d="M4 14.500h2.500a1 1 0 0 1 1 1V19a1 1 0 0 1-1 1H6a2 2 0 0 1-2-2zM20 14.500h-2.500a1 1 0 0 0-1 1V19a1 1 0 0 0 1 1h.5a2 2 0 0 0 2-2z" fill="#000"/>"##,
    Hide: r##"<path d="M4 4l16 16M9.500 6A9 9 0 0 1 12 5.500c6 0 9.500 6.500 9.500 6.500a16 16 0 0 1-3 3.700M6 7.700A16 16 0 0 0 2.500 12S6 18.500 12 18.500a9 9 0 0 0 4-1"/>"##,
    List: r##"<path d="M9 6h11M9 12h11M9 18h11M4.500 6v.1M4.500 12v.1M4.500 18v.1"/>"##,
    Lock: r##"<rect x="5" y="10.500" width="14" height="10" rx="2"/><path d="M8 10.500V8a4 4 0 0 1 8 0v2.500"/>"##,
    Merge: r##"<path d="M4 6h4c4 0 4 6 8 6h4M4 18h4c4 0 4-6 8-6M17 8.500l3.500 3.500-3.500 3.500"/>"##,
    Moon: r##"<path d="M20 14.500A8.500 8.500 0 0 1 9.500 4a8.500 8.500 0 1 0 10.500 10.500z"/>"##,
    More: r##"<path d="M5.500 12v.1M12 12v.1M18.500 12v.1" stroke-width="3.400"/>"##,
    Next: r##"<path d="M6 6l9 6-9 6z" fill="#000"/><path d="M18.500 6v12"/>"##,
    Pause: r##"<path d="M8.500 6v12M15.500 6v12" stroke-width="4"/>"##,
    Picture: r##"<rect x="3.500" y="4.500" width="17" height="15" rx="2"/><path d="M4 17l5-5 4 4 2.500-2.500L20 18"/><circle cx="15.500" cy="9" r="1.200"/>"##,
    Play: r##"<path d="M8 5.500l10.500 6.500L8 18.500z" fill="#000"/>"##,
    Previous: r##"<path d="M18 6l-9 6 9 6z" fill="#000"/><path d="M5.500 6v12"/>"##,
    Rewind: r##"<path d="M12 4.200a8.300 8.300 0 1 1-8.300 8.300"/><path d="M12.500 1L8.700 4.200l3.800 3.300z" fill="#000" stroke-width="1"/>"##,
    Search: r##"<circle cx="10.500" cy="10.500" r="6"/><path d="M15 15l5 5"/>"##,
    Sort: r##"<path d="M4 7h16M4 12h11M4 17h6"/>"##,
    Speed: r##"<path d="M4.500 18a9 9 0 1 1 15 0"/><path d="M12 14l4-5"/>"##,
    Split: r##"<path d="M4 12h5c4 0 4-6 8-6h3M9 12c4 0 4 6 8 6h3"/>"##,
    Stop: r##"<rect x="7" y="7" width="10" height="10" rx="1" fill="#000"/>"##,
    Trash: r##"<path d="M4.500 6.500h15M9.500 6V4h5v2M6.500 6.500l1 13.500h9l1-13.500M10 10.500v5.500M14 10.500v5.500"/>"##,
}

impl Symbol {
    pub fn icon(self, size: u16) -> icon::Icon {
        icon::icon(icon::from_svg_bytes(self.svg()).symbolic(true)).size(size)
    }
}
