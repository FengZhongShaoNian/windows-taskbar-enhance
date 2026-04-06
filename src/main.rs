#![windows_subsystem = "windows"]

use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::env;
use std::path::PathBuf;
use std::sync::RwLock;
use windows::{
    core::*,
    Win32::Foundation::*,
    Win32::System::LibraryLoader::GetModuleHandleW,
    Win32::UI::Shell::{self, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW},
    Win32::UI::WindowsAndMessaging::*,
};

const CONFIG_FILE: &str = "config.json";
const TRAY_ICON_ID: u32 = 1001;
const WM_TRAYICON: u32 = WM_USER + 1;

const TASKBAR_CLASSES: [&str; 3] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "MSTaskListWClass"];

static CONFIG: Lazy<RwLock<Config>> = Lazy::new(|| RwLock::new(Config::load()));
static HOOK_HANDLE: Lazy<RwLock<Option<HHOOK>>> = Lazy::new(|| RwLock::new(None));

#[derive(Serialize, Deserialize, Clone)]
struct Config {
    server_url: String,
    reverse_scroll: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server_url: "http://127.0.0.1:9876".to_string(),
            reverse_scroll: false,
        }
    }
}

impl Config {
    fn load() -> Self {
        let path = Self::config_path();
        if let Ok(data) = std::fs::read_to_string(path) {
            serde_json::from_str(&data).unwrap_or_default()
        } else {
            let cfg = Self::default();
            cfg.save();
            cfg
        }
    }

    fn save(&self) {
        let path = Self::config_path();
        if let Ok(data) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, data);
        }
    }

    fn config_path() -> PathBuf {
        let exe_path = env::current_exe();
        let app_dir = match exe_path {
            Ok(path) => {
                let parent = path.parent();
                if let Some(parent) = parent {
                    Some((*parent).to_path_buf())
                }else {
                    None
                }
            }
            Err(e) => {
                eprintln!("获取可执行文件路径失败: {}", e);
                None
            }
        };
        let app_dir = app_dir.unwrap_or(PathBuf::from("."));

        println!("应用所在目录: {}", app_dir.display());
        app_dir.join(CONFIG_FILE)
    }
}

fn send_http_request(endpoint: &str) {
    let cfg = CONFIG.read().unwrap();
    let url = format!("{}/{}", cfg.server_url, endpoint);
    std::thread::spawn(move || {
        if let Err(e) = reqwest::blocking::get(&url) {
            eprintln!("HTTP request failed: {}", e);
        }
    });
}

fn handle_scroll(delta: i16) {
    let reverse = CONFIG.read().unwrap().reverse_scroll;
    let endpoint = if delta > 0 {
        if reverse { "up" } else { "down" }
    } else {
        if reverse { "down" } else { "up" }
    };
    println!("endpoint: {endpoint}");
    send_http_request(endpoint);
}

fn is_taskbar_window(hwnd: HWND) -> bool {
    let mut class_name = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut class_name) };
    if len > 0 {
        let name = String::from_utf16_lossy(&class_name[..len as usize]);
        println!("classname: {name}");
        TASKBAR_CLASSES.contains(&name.as_str())
    } else {
        false
    }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_MOUSEWHEEL {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let delta = (info.mouseData >> 16) as i16;
        let mut pt = POINT::default();
        let pos = GetCursorPos(&mut pt);
        if pos.is_ok() {
            let hwnd = WindowFromPoint(pt);
            if is_taskbar_window(hwnd) {
                handle_scroll(delta);
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

fn install_hook() -> std::result::Result<(), Box<dyn std::error::Error>> {
    unsafe {
        let hmod = GetModuleHandleW(None)?;
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hmod, 0)?;
        if hook.is_invalid() {
            return Err("Failed to install hook".into());
        }
        *HOOK_HANDLE.write().unwrap() = Some(hook);
        Ok(())
    }
}

fn uninstall_hook() {
    if let Some(hook) = HOOK_HANDLE.write().unwrap().take() {
        unsafe { UnhookWindowsHookEx(hook).unwrap(); }
    }
}

fn create_tray_icon(window: HWND) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = window;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAYICON;
    nid.hIcon = unsafe { LoadIconW(HINSTANCE::default(), IDI_APPLICATION)? };
    let tip = "GNOME Workspace Scroller\n右键菜单";
    for (i, ch) in tip.encode_utf16().chain(Some(0)).enumerate() {
        if i < 128 { nid.szTip[i] = ch; }
    }
    unsafe { Shell::Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool()
        .then_some(()).ok_or("Failed to create tray icon")?;
    Ok(())
}

fn destroy_tray_icon(window: HWND) {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = window;
    nid.uID = TRAY_ICON_ID;
    unsafe { Shell::Shell_NotifyIconW(NIM_DELETE, &nid); }
}

fn show_context_menu(window: HWND) {
    let menu = unsafe { CreatePopupMenu() }.unwrap();
    unsafe {
        AppendMenuW(menu, MF_STRING, 1, w!("重新加载配置")).expect("添加菜单失败");
        AppendMenuW(menu, MF_STRING, 2, w!("退出")).expect("添加菜单失败");
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).expect("获取鼠标位置失败");
        SetForegroundWindow(window);
        TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, 0, window, None);
        PostMessageW(window, WM_NULL, WPARAM(0), LPARAM(0)).expect("PostMessageW失败");
        DestroyMenu(menu).expect("DestroyMenu失败");
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            if lparam.0 as u32 == WM_RBUTTONUP {
                show_context_menu(hwnd);
            }
        }
        WM_COMMAND => {
            match wparam.0 as u16 {
                1 => {
                    *CONFIG.write().unwrap() = Config::load();
                }
                2 => {
                    PostQuitMessage(0);
                }
                _ => {}
            }
        }
        WM_DESTROY => {
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}

fn run_message_loop() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let class_name = w!("GNOME_Scroll_Tray");
    let instance = unsafe { GetModuleHandleW(None)? };
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wndproc),
        hInstance: HINSTANCE::from(instance),
        lpszClassName: PCWSTR::from(class_name),
        ..Default::default()
    };
    let atom = unsafe { RegisterClassW(&wc) };
    if atom == 0 {
        return Err("Failed to register window class".into());
    }
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("TrayWindow"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            None,
            None,
            instance,
            None,
        )
    };
    if hwnd.0 == 0 {
        return Err("Failed to create window".into());
    }
    create_tray_icon(hwnd)?;
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    destroy_tray_icon(hwnd);
    Ok(())
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    if let Some(dir) = Config::config_path().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    install_hook()?;
    run_message_loop()?;
    uninstall_hook();
    Ok(())
}