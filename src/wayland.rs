use crate::Result;
use std::io::{ErrorKind, PipeWriter, pipe};
use std::os::{fd::AsFd, unix::net::UnixListener};
use std::{fs, path::Path};
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{Event, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols::wp::security_context::v1::client::{
    wp_security_context_manager_v1::WpSecurityContextManagerV1, wp_security_context_v1::WpSecurityContextV1,
};

struct State;

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: WpSecurityContextManagerV1);
delegate_noop!(State: WpSecurityContextV1);

fn connect() -> Result<(GlobalList, EventQueue<State>)> {
    Ok(registry_queue_init(&Connection::connect_to_env()?)?)
}

/// Opens a second Wayland socket that hides what sandboxed apps shouldn't use.
pub fn restrict(socket: &Path, app: &str) -> Result<PipeWriter> {
    let (globals, mut queue) = connect()?;
    let qh = queue.handle();
    let manager: WpSecurityContextManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "this compositor can't restrict Wayland apps (security-context-v1)")?;

    if let Err(e) = fs::remove_file(socket)
        && e.kind() != ErrorKind::NotFound
    {
        return Err(e.into());
    }
    let listener = UnixListener::bind(socket)?;
    let (closed, alive) = pipe()?;
    let context = manager.create_listener(listener.as_fd(), closed.as_fd(), &qh, ());
    context.set_sandbox_engine("bubblejail".into());
    context.set_app_id(app.into());
    context.commit();
    context.destroy();
    queue.roundtrip(&mut State)?;
    Ok(alive)
}

/// Names of everything the compositor offers us.
pub fn interfaces() -> Result<Vec<String>> {
    Ok(connect()?
        .0
        .contents()
        .with_list(|list| list.iter().map(|global| global.interface.clone()).collect()))
}
