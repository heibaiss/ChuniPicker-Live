use crate::queue::AppState;
use std::sync::Arc;
use tokio::sync::watch;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::mpsc;

    const MOD_NOREPEAT: u32 = 0x4000;
    const VK_PRIOR: u32 = 0x21; // PgUp
    const VK_NEXT: u32 = 0x22; // PgDn
    const WM_QUIT: u32 = 0x0012;
    const WM_HOTKEY: u32 = 0x0312;

    const HOTKEY_PREV: i32 = 1;
    const HOTKEY_NEXT: i32 = 2;

    #[repr(C)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct MSG {
        hwnd: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: POINT,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterHotKey(hwnd: isize, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: isize, id: i32) -> i32;
        fn PeekMessageW(
            lp_msg: *mut MSG,
            hwnd: isize,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
            w_remove_msg: u32,
        ) -> i32;
        fn GetMessageW(
            lp_msg: *mut MSG,
            hwnd: isize,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
        fn PostThreadMessageW(id_thread: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    pub fn spawn_global_hotkeys(state: Arc<AppState>, mut shutdown_rx: watch::Receiver<bool>) {
        let rt_handle = tokio::runtime::Handle::current();
        let (tid_tx, tid_rx) = mpsc::sync_channel::<u32>(1);

        let thread_state = Arc::clone(&state);
        std::thread::Builder::new()
            .name("chuni-hotkeys".to_owned())
            .spawn(move || unsafe {
                let mut msg = MSG {
                    hwnd: 0,
                    message: 0,
                    wparam: 0,
                    lparam: 0,
                    time: 0,
                    pt: POINT { x: 0, y: 0 },
                };
                // Ensure Win32 message queue exists before posting WM_QUIT on shutdown.
                PeekMessageW(&mut msg, 0, 0, 0, 0);
                let tid = GetCurrentThreadId();
                let _ = tid_tx.send(tid);

                let ok_prev = RegisterHotKey(0, HOTKEY_PREV, MOD_NOREPEAT, VK_PRIOR) != 0;
                let ok_next = RegisterHotKey(0, HOTKEY_NEXT, MOD_NOREPEAT, VK_NEXT) != 0;
                if ok_prev && ok_next {
                    thread_state.push_log(
                        "info",
                        "快捷键",
                        "已注册全局切歌快捷键：PgUp (上一首) / PgDn (下一首)",
                    );
                } else {
                    thread_state.push_log(
                        "warn",
                        "快捷键",
                        "部分全局快捷键注册失败（可能被其他程序占用），可在网页控制台使用页面按键切换",
                    );
                }

                while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                    if msg.message == WM_HOTKEY {
                        if !thread_state.rules().enable_global_hotkeys {
                            continue;
                        }
                        let st = Arc::clone(&thread_state);
                        match msg.wparam as i32 {
                            HOTKEY_PREV => {
                                rt_handle.spawn(async move {
                                    if let Err(err) = st.jump_prev().await {
                                        st.push_log("warn", "快捷键", &err);
                                    }
                                });
                            }
                            HOTKEY_NEXT => {
                                rt_handle.spawn(async move {
                                    if let Err(err) = st.jump_next().await {
                                        st.push_log("warn", "快捷键", &err);
                                    }
                                });
                            }
                            _ => {}
                        }
                    }
                }

                UnregisterHotKey(0, HOTKEY_PREV);
                UnregisterHotKey(0, HOTKEY_NEXT);
            })
            .ok();

        tokio::spawn(async move {
            let Ok(tid) = tid_rx.recv() else {
                return;
            };
            while !*shutdown_rx.borrow() {
                if shutdown_rx.changed().await.is_err() {
                    break;
                }
            }
            for _ in 0..5 {
                let posted = unsafe { PostThreadMessageW(tid, WM_QUIT, 0, 0) };
                if posted != 0 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        });
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn spawn_global_hotkeys(_state: Arc<AppState>, _shutdown_rx: watch::Receiver<bool>) {}
}

pub use imp::spawn_global_hotkeys;
