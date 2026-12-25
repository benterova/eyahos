//! Tells which processes play or record sound right now, from PipeWire's list of nodes.
use pipewire as pw;
use std::{
    cell::RefCell,
    collections::HashMap,
    fs::File,
    io::Write,
    os::fd::FromRawFd,
    rc::Rc,
    sync::mpsc::Sender,
};

/// Who plays or records. Inside a Flatpak sandbox the process numbers are different, so the names count there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stream {
    pub pids: Vec<u32>,
    pub binary: String,
    pub app_id: String,
    /// Records, for example in a call.
    pub capture: bool,
}

/// Returns a pipe that becomes readable when a new list is in the channel.
pub fn spawn(uid: u32, tx: Sender<Vec<Stream>>) -> File {
    let mut p = [0; 2];
    unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
    let (r, w) = unsafe { (File::from_raw_fd(p[0]), File::from_raw_fd(p[1])) };
    // Before the first thread starts, so nothing reads the environment at the same time.
    unsafe { std::env::set_var("PIPEWIRE_RUNTIME_DIR", format!("/run/user/{uid}")) };
    std::thread::spawn(move || {
        pw::init();
        loop {
            let _ = session(&tx, &w);
            let _ = tx.send(vec![]);
            let _ = (&w).write(b"x");
            // PipeWire is not running or was restarted.
            std::thread::sleep(std::time::Duration::from_secs(10));
        }
    });
    r
}

fn session(tx: &Sender<Vec<Stream>>, w: &File) -> Result<(), pw::Error> {
    let main = pw::main_loop::MainLoopRc::new(None)?;
    let core = pw::context::ContextRc::new(&main, None)?.connect_rc(None)?;
    let registry = core.get_registry_rc()?;
    let quit = main.clone();
    let _core = core
        .add_listener_local()
        .error(move |id, _, _, _| {
            if id == 0 {
                quit.quit()
            }
        })
        .register();
    type Nodes = HashMap<u32, (pw::node::Node, pw::node::NodeListener)>;
    let nodes: Rc<RefCell<Nodes>> = Default::default();
    let running: Rc<RefCell<HashMap<u32, Stream>>> = Default::default();
    // Every program connected to PipeWire: its real process number and, for a sandbox, the name of the application.
    let clients: Rc<RefCell<HashMap<u32, (u32, String)>>> = Default::default();
    let send = {
        let (tx, w, running) = (tx.clone(), w.try_clone().expect("pipe"), running.clone());
        Rc::new(move || {
            let _ = tx.send(running.borrow().values().cloned().collect());
            let _ = (&w).write(b"x");
        })
    };
    let (n2, r2, s2, reg2, c2, c3) = (nodes.clone(), running.clone(), send.clone(), registry.clone(), clients.clone(), clients);
    let _reg = registry
        .add_listener_local()
        .global(move |g| {
            if g.type_ == pw::types::ObjectType::Client {
                let get = |k| g.props.and_then(|p| p.get(k)).unwrap_or_default();
                let app = Some(get("pipewire.access.portal.app_id")).filter(|a| !a.is_empty()).unwrap_or(get("pipewire.sec.app-id"));
                c2.borrow_mut().insert(g.id, (get("pipewire.sec.pid").parse().unwrap_or(0), app.to_string()));
                return;
            }
            if g.type_ != pw::types::ObjectType::Node || !g.props.is_some_and(|p| p.get("media.class").is_some_and(|c| c.starts_with("Stream/"))) {
                return;
            }
            let Ok(node) = reg2.bind::<pw::node::Node, _>(g) else { return };
            let (id, running, send, clients) = (g.id, r2.clone(), s2.clone(), c2.clone());
            let known: RefCell<Stream> = Default::default();
            let l = node
                .add_listener_local()
                .info(move |i| {
                    let on = matches!(i.state(), pw::node::NodeState::Running);
                    // Later events only carry what changed, so the names are kept from the event that had them.
                    let mut s = known.borrow_mut();
                    if let Some(props) = i.props().filter(|p| p.get("media.class").is_some()) {
                        let get = |k| props.get(k).unwrap_or_default();
                        let client = clients.borrow().get(&get("client.id").parse().unwrap_or(0)).cloned().unwrap_or_default();
                        *s = Stream { pids: vec![client.0], binary: get("application.process.binary").into(), app_id: get("pipewire.access.portal.app_id").into(), capture: get("media.class").starts_with("Stream/Input") };
                        s.pids.extend(get("application.process.id").parse::<u32>());
                        if s.app_id.is_empty() {
                            s.app_id = client.1
                        }
                    }
                    let s = s.clone();
                    // The filters of the sound system itself name no program.
                    let changed = if on && !(s.pids.len() <= 1 && s.binary.is_empty() && s.app_id.is_empty()) {
                        running.borrow_mut().insert(id, s.clone()) != Some(s)
                    } else {
                        running.borrow_mut().remove(&id).is_some()
                    };
                    if changed {
                        send()
                    }
                })
                .register();
            n2.borrow_mut().insert(id, (node, l));
        })
        .global_remove(move |id| {
            nodes.borrow_mut().remove(&id);
            c3.borrow_mut().remove(&id);
            let was = running.borrow_mut().remove(&id).is_some();
            if was {
                send()
            }
        })
        .register();
    main.run();
    Ok(())
}
