//! Single-instance guard using a named mutex, plus a named event a second
//! launch uses to ask the running instance to show its window.

use std::sync::mpsc::{Receiver, channel};

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
};

const MUTEX_NAME: &str = "Local\\ZeroOne.SingleInstance.Mutex";
const EVENT_NAME: &str = "Local\\ZeroOne.SingleInstance.Show";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Held for the process lifetime; dropping releases the mutex.
pub struct InstanceGuard {
    mutex: HANDLE,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.mutex) };
    }
}

pub enum Acquire {
    /// We are the first instance. The receiver fires when another launch
    /// asks us to show the window.
    Primary(InstanceGuard, Receiver<()>),
    /// Another instance is running and has been told to show itself.
    AlreadyRunning,
}

pub fn acquire() -> Acquire {
    let mutex_name = wide(MUTEX_NAME);
    let event_name = wide(EVENT_NAME);
    unsafe {
        let mutex = CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr());
        if !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            let ev = OpenEventW(EVENT_MODIFY_STATE, 0, event_name.as_ptr());
            if !ev.is_null() {
                SetEvent(ev);
                CloseHandle(ev);
            }
            return Acquire::AlreadyRunning;
        }

        let (tx, rx) = channel();
        // auto-reset event, initially non-signalled
        let ev = CreateEventW(std::ptr::null(), 0, 0, event_name.as_ptr());
        if !ev.is_null() {
            let ev = ev as usize;
            std::thread::Builder::new()
                .name("single-instance".into())
                .spawn(move || {
                    loop {
                        if WaitForSingleObject(ev as HANDLE, INFINITE) != 0 {
                            break;
                        }
                        if tx.send(()).is_err() {
                            break;
                        }
                    }
                })
                .ok();
        }
        Acquire::Primary(InstanceGuard { mutex }, rx)
    }
}
