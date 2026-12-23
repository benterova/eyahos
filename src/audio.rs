//! Tells which processes play or record sound right now, from PipeWire's list of nodes.
use pipewire as pw;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs::File,
    io::Write,
    os::fd::FromRawFd,
    rc::Rc,
    sync::mpsc::Sender,
};

/// Returns a pipe that becomes readable when a new list is in the channel.
pub fn spawn(uid: u32, tx: Sender<HashSet<u32>>) -> File {
    let mut p = [0; 2];
    unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
    let (r, w) = unsafe { (File::from_raw_fd(p[0]), File::from_raw_fd(p[1])) };
    // Before the first thread starts, so nothing reads the environment at the same time.
    unsafe { std::env::set_var("PIPEWIRE_RUNTIME_DIR", format!("/run/user/{uid}")) };
    std::thread::spawn(move || {
        pw::init();
        loop {
            let _ = session(&tx, &w);
            let _ = tx.send(HashSet::new());
            let _ = (&w).write(b"x");
            // PipeWire is not running or was restarted.
            std::thread::sleep(std::time::Duration::from_secs(10));
        }
    });
    r
}

fn session(tx: &Sender<HashSet<u32>>, w: &File) -> Result<(), pw::Error> {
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
    let running: Rc<RefCell<HashMap<u32, u32>>> = Default::default();
    let send = {
        let (tx, w, running) = (tx.clone(), w.try_clone().expect("pipe"), running.clone());
        Rc::new(move || {
            let _ = tx.send(running.borrow().values().copied().collect());
            let _ = (&w).write(b"x");
        })
    };
    let (n2, r2, s2, reg2) = (nodes.clone(), running.clone(), send.clone(), registry.clone());
    let _reg = registry
        .add_listener_local()
        .global(move |g| {
            if g.type_ != pw::types::ObjectType::Node || !g.props.is_some_and(|p| p.get("media.class").is_some_and(|c| c.starts_with("Stream/"))) {
                return;
            }
            let Ok(node) = reg2.bind::<pw::node::Node, _>(g) else { return };
            let (id, running, send) = (g.id, r2.clone(), s2.clone());
            let l = node
                .add_listener_local()
                .info(move |i| {
                    let pid = i.props().and_then(|p| p.get("application.process.id")?.parse::<u32>().ok());
                    let on = matches!(i.state(), pw::node::NodeState::Running);
                    let changed = match (on, pid) {
                        (true, Some(p)) => running.borrow_mut().insert(id, p) != Some(p),
                        _ => running.borrow_mut().remove(&id).is_some(),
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
            let was = running.borrow_mut().remove(&id).is_some();
            if was {
                send()
            }
        })
        .register();
    main.run();
    Ok(())
}
