//! Settings from /etc/foreground.conf: one `key = value` per line. Missing keys keep the values below.
pub struct Config {
    pub uid: u32,
    /// CPU share of the desktop itself, the application in front and hidden applications. The kernel's default is 100.
    pub shell_weight: u64,
    pub top_weight: u64,
    pub hidden_weight: u64,
    /// Upper limit for the clock and core choice of hidden applications, in percent of the fastest core.
    pub hidden_clamp: u64,
    /// Lower limit for the desktop at all times, and for the desktop and the application in front while boosted.
    pub base_shell: u64,
    pub boost_shell: u64,
    pub boost_top: u64,
    pub boost_touch_ms: u64,
    pub boost_start_ms: u64,
    /// While boosted, cores only enter sleep states that they leave within this many microseconds. 0 turns it off.
    pub boost_wake_latency: i32,
    /// Lowest clock of the graphics processor in MHz while boosted. 0 leaves it alone.
    pub boost_gpu_mhz: u64,
    /// The kernel's rule for how deep an idle core may sleep, for as long as this program runs. Empty leaves it alone.
    pub idle_governor: String,
    /// Observes steady animations and gives them just enough speed.
    pub adapt: bool,
    /// Refresh rate of the screen in Hz while a video with sound plays that fits it. 0 never changes it.
    pub video_refresh: u32,
    /// Below this charge the Automatic mode works like Saver, as long as nothing charges.
    pub saver_below: u64,
    /// Memory in MB that is swapped out only when nothing else is left.
    pub shell_memory_low: u64,
    pub top_memory_low: u64,
    /// Seconds after which a hidden application gives memory back, how much of it, and only below this much free memory.
    pub reclaim_after: u64,
    pub reclaim_percent: u64,
    pub reclaim_below: u64,
    /// The buffers of the graphics driver count as well when a hidden application gives memory back.
    pub reclaim_graphics: bool,
    /// Seconds after which a browser tab in the background is compressed, also below `reclaim_below`. 0 turns it off.
    pub tabs_after: u64,
    /// Moves an application ahead of all others while it is in a call: its share of the processor, the floor for its speed in percent,
    /// and the memory in MB that is swapped out only when nothing else is left.
    pub call: bool,
    pub call_weight: u64,
    pub call_clamp: u64,
    pub call_memory_low: u64,
    /// Limits the wake-up time of the cores during a call too, as `boost_wake_latency` does while boosted.
    pub call_wake: bool,
    /// Names of applications that are stopped while hidden. They receive no messages then.
    pub freeze: Vec<String>,
}

impl Config {
    pub fn load() -> Self {
        let mut c = Config {
            uid: 1000, shell_weight: 1000, top_weight: 800, hidden_weight: 10, hidden_clamp: 40, base_shell: 0, boost_shell: 30, boost_top: 60,
            boost_touch_ms: 800, boost_start_ms: 3000, boost_wake_latency: 100, boost_gpu_mhz: 0, idle_governor: "teo".into(), adapt: true, video_refresh: 0, saver_below: 15, shell_memory_low: 200, top_memory_low: 800,
            reclaim_after: 0, reclaim_percent: 50, reclaim_below: 900, reclaim_graphics: false, tabs_after: 60, call: true, call_weight: 3000, call_clamp: 30, call_memory_low: 400, call_wake: false, freeze: vec![],
        };
        let text = std::fs::read_to_string(std::env::var("FOREGROUND_CONF").as_deref().unwrap_or("/etc/foreground.conf")).unwrap_or_default();
        for l in text.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty()) {
            let Some((k, v)) = l.split_once('=').map(|(k, v)| (k.trim(), v.trim())) else {
                eprintln!("ignored: {l}");
                continue;
            };
            if k == "freeze" {
                c.freeze = v.split_whitespace().map(str::to_string).collect();
                continue;
            }
            if k == "idle_governor" {
                c.idle_governor = v.to_string();
                continue;
            }
            let Ok(n) = v.parse::<u64>() else {
                eprintln!("not a number: {l}");
                continue;
            };
            let pct = n.min(100);
            match k {
                "uid" => c.uid = n as u32,
                "shell_weight" => c.shell_weight = n.clamp(1, 10000),
                "top_weight" => c.top_weight = n.clamp(1, 10000),
                "hidden_weight" => c.hidden_weight = n.clamp(1, 10000),
                "hidden_clamp" => c.hidden_clamp = pct,
                "base_shell" => c.base_shell = pct,
                "boost_shell" => c.boost_shell = pct,
                "boost_top" => c.boost_top = pct,
                "boost_touch_ms" => c.boost_touch_ms = n,
                "boost_start_ms" => c.boost_start_ms = n,
                "boost_wake_latency" => c.boost_wake_latency = n as i32,
                "boost_gpu_mhz" => c.boost_gpu_mhz = n,
                "adapt" => c.adapt = n != 0,
                "video_refresh" => c.video_refresh = n.min(240) as u32,
                "saver_below" => c.saver_below = pct,
                "shell_memory_low" => c.shell_memory_low = n,
                "top_memory_low" => c.top_memory_low = n,
                "reclaim_after" => c.reclaim_after = n,
                "reclaim_percent" => c.reclaim_percent = pct,
                "reclaim_below" => c.reclaim_below = n,
                "reclaim_graphics" => c.reclaim_graphics = n != 0,
                "tabs_after" => c.tabs_after = n,
                "call" => c.call = n != 0,
                "call_weight" => c.call_weight = n.clamp(1, 10000),
                "call_clamp" => c.call_clamp = pct,
                "call_memory_low" => c.call_memory_low = n,
                "call_wake" => c.call_wake = n != 0,
                _ => eprintln!("unknown setting: {k}"),
            }
        }
        c
    }
}
