//! Acorda o laço principal a partir de outras threads.

#[cfg(unix)]
pub use unix::Waker;
#[cfg(windows)]
pub use win::Waker;

#[cfg(unix)]
mod unix {
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::Arc,
    time::Duration,
};

#[derive(Clone)]
pub struct Waker(Arc<OwnedFd>);

impl Waker {
    pub fn new() -> io::Result<Self> {
        // SAFETY: eventfd devolve um descritor novo, cuja posse passa ao OwnedFd.
        unsafe {
            let fd = libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(Arc::new(OwnedFd::from_raw_fd(fd))))
        }
    }

    pub fn wake(&self) {
        let one = 1u64;
        // SAFETY: escreve 8 bytes válidos; se o contador estiver cheio, já há um aviso pendente.
        unsafe { libc::write(self.0.as_raw_fd(), (&raw const one).cast(), 8) };
    }

    fn clear(&self) {
        let mut v = 0u64;
        // SAFETY: lê 8 bytes para um u64 local; o descritor é não bloqueante.
        unsafe { libc::read(self.0.as_raw_fd(), (&raw mut v).cast(), 8) };
    }

    /// Espera por dados em `fd`, por um aviso ou pelo fim do prazo.
    /// Devolve se `fd` tem algo a ler (ou foi fechado).
    pub fn wait(&self, fd: RawFd, timeout: Duration) -> io::Result<bool> {
        let mut fds = [
            libc::pollfd { fd, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: self.0.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        let ts = libc::timespec {
            tv_sec: timeout.as_secs() as _,
            tv_nsec: timeout.subsec_nanos() as _,
        };
        // SAFETY: `fds` tem dois elementos e `ts` vive durante a chamada.
        let n = unsafe { libc::ppoll(fds.as_mut_ptr(), 2, &ts, std::ptr::null()) };
        if n < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::Interrupted { Ok(false) } else { Err(e) };
        }
        if fds[1].revents != 0 {
            self.clear();
        }
        Ok(fds[0].revents != 0)
    }
}
}

#[cfg(windows)]
mod win {
    use std::{io, sync::Arc, time::Duration};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Threading::{CreateEventW, SetEvent},
        UI::WindowsAndMessaging::{MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT},
    };

    struct Event(HANDLE);
    // SAFETY: eventos do Windows podem ser usados por qualquer thread.
    unsafe impl Send for Event {}
    unsafe impl Sync for Event {}

    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY: criado em `Waker::new` e fechado uma vez.
            unsafe { CloseHandle(self.0) };
        }
    }

    #[derive(Clone)]
    pub struct Waker(Arc<Event>);

    impl Waker {
        pub fn new() -> io::Result<Self> {
            // SAFETY: evento anônimo com rearme automático.
            let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
            if h.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(Arc::new(Event(h))))
        }

        pub fn wake(&self) {
            // SAFETY: o evento vive enquanto houver um Waker.
            unsafe { SetEvent(self.0 .0) };
        }

        /// Espera por um aviso, por mensagens de janela ou pelo fim do prazo.
        pub fn wait_messages(&self, timeout: Duration) {
            let ms = timeout.as_micros().div_ceil(1000).min(60_000) as u32;
            // SAFETY: um único identificador válido.
            unsafe { MsgWaitForMultipleObjectsEx(1, &self.0 .0, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        }
    }
}
