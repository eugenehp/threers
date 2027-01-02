//! Something in the window: Wayland shows none until it has contents. A
//! program would have a renderer; this fills it with one colour, by hand.

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
pub struct Paint;

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
impl Paint {
    pub fn new(_: &threers_window::Window) -> Self {
        Self
    }
    pub fn draw(&mut self, _: &threers_window::Window) {}
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub use wayland::Paint;

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod wayland {
    use std::fs::File;
    use std::os::fd::{AsFd, FromRawFd};

    use threers_window::raw_window_handle::{
        HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
    };
    use threers_window::Window;
    use wayland_client::backend::{Backend, ObjectId};
    use wayland_client::globals::{registry_queue_init, GlobalListContents};
    use wayland_client::protocol::{wl_buffer, wl_registry, wl_shm, wl_shm_pool, wl_surface};
    use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle};

    struct Nothing;

    pub struct Paint(Option<(EventQueue<Nothing>, wl_shm::WlShm, wl_surface::WlSurface)>);

    impl Paint {
        pub fn new(window: &Window) -> Self {
            let display = window.display_handle().unwrap().as_raw();
            let surface = window.window_handle().unwrap().as_raw();
            let (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(s)) = (display, surface)
            else {
                return Self(None); // X11, which shows an empty window
            };
            // SAFETY: the window's own, which it outlives.
            let backend = unsafe { Backend::from_foreign_display(d.display.as_ptr().cast()) };
            let conn = Connection::from_backend(backend);
            let (globals, queue) = registry_queue_init::<Nothing>(&conn).unwrap();
            let shm = globals.bind(&queue.handle(), 1..=1, ()).unwrap();
            // SAFETY: as above.
            let id = unsafe {
                ObjectId::from_ptr(
                    wl_surface::WlSurface::interface(),
                    s.surface.as_ptr().cast(),
                )
            };
            let surface = wl_surface::WlSurface::from_id(&conn, id.unwrap()).unwrap();
            Self(Some((queue, shm, surface)))
        }

        pub fn draw(&mut self, window: &Window) {
            let Some((queue, shm, surface)) = &mut self.0 else {
                return;
            };
            queue.dispatch_pending(&mut Nothing).unwrap();
            let qh = queue.handle();
            let size = window.inner_size();
            let (w, h) = (size.width as i32, size.height as i32);
            // SAFETY: a new file of memory, owned from here on.
            let file = unsafe {
                File::from_raw_fd(libc::memfd_create(c"paint".as_ptr(), libc::MFD_CLOEXEC))
            };
            let pixels = [0x40u8, 0x60, 0x20, 0xff].repeat((w * h) as usize);
            std::io::Write::write_all(&mut &file, &pixels).unwrap();
            let pool = shm.create_pool(file.as_fd(), w * h * 4, &qh, ());
            let format = wl_shm::Format::Argb8888;
            let buffer = pool.create_buffer(0, w, h, w * 4, format, &qh, ());
            pool.destroy();
            surface.attach(Some(&buffer), 0, 0);
            surface.damage(0, 0, i32::MAX, i32::MAX);
            surface.commit();
            queue.flush().unwrap();
        }
    }

    impl Dispatch<wl_buffer::WlBuffer, ()> for Nothing {
        fn event(
            _: &mut Self,
            buffer: &wl_buffer::WlBuffer,
            _: wl_buffer::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            buffer.destroy(); // released: it has been shown
        }
    }
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Nothing {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    delegate_noop!(Nothing: ignore wl_shm::WlShm);
    delegate_noop!(Nothing: wl_shm_pool::WlShmPool);
}
