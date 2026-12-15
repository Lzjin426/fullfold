//! macOS 原生 Carbon 全局热键：主线程安全注册/注销 + 应用事件目标回调。
//!
//! - 使用系统 `Carbon.framework`（零新增 crate），`RegisterEventHotKey` 无需辅助功能权限；
//! - 注册与注销统一切到主线程（已在主线程直接同步执行，否则 `dispatch_sync_f` 到主队列），
//!   应用事件目标只在主线程 RunLoop 上派发按键；
//! - 回调只做一次非阻塞 `try_send(Pressed)`，不读剪贴板、不抢焦点、不前置窗口；
//! - 事件处理器进程内只安装一次，回调靠静态发送端与活动热键 ID 过滤过期事件。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::HotkeyEvent;

type EventHandlerUPP = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;
type DispatchFunction = unsafe extern "C" fn(*mut c_void);

/// Carbon `EventHotKeyID`（OSType signature + UInt32 id）。
#[repr(C)]
#[derive(Clone, Copy)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

/// Carbon `EventTypeSpec`。
#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: EventHandlerUPP,
        num_types: usize,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        hotkey_id: EventHotKeyID,
        target: *mut c_void,
        options: u32,
        out_ref: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(hotkey_ref: *mut c_void) -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        buffer_size: usize,
        actual_size: *mut usize,
        data: *mut c_void,
    ) -> i32;
}

// libSystem 符号由标准库默认链接提供。
unsafe extern "C" {
    fn pthread_main_np() -> i32;
    // `dispatch_get_main_queue()` 在头文件里是返回 `&_dispatch_main_q` 的内联函数，
    // 这里直接取主队列全局对象的地址。
    static _dispatch_main_q: u8;
    fn dispatch_sync_f(queue: *mut c_void, context: *mut c_void, work: DispatchFunction);
}

const HOTKEY_SIGNATURE: u32 = u32::from_be_bytes(*b"FULD");
const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const K_EVENT_HOT_KEY_PRESSED: u32 = 5;
const K_EVENT_PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const TYPE_EVENT_HOTKEY_ID: u32 = u32::from_be_bytes(*b"hkid");

/// `CarbonEvents.h` 的 HotKeyOptions（本机 macOS 27.2 SDK 仅定义这两个常量）：
/// `kEventHotKeyNoOptions = 0`、`kEventHotKeyExclusive = (1 << 0)`；SDK 中没有
/// `kEventHotKeyNoAutoRepeat` 位，不要凭经验臆造。
///
/// Carbon 对第三方非独占热键的系统边界：非独占热键允许同一组合键被多个应用同时注册且
/// 全部收到事件（会双触发）；传 `kEventHotKeyExclusive` 后，只要我们的独占注册处于启用
/// 状态，同组合键的非独占注册者会被系统压制、不再收到事件，因此不会与旧式第三方应用
/// 双触发。与另一个独占注册者（或本进程重复注册）冲突时，系统返回
/// `eventHotKeyExistsErr`（-9878），我们据此回传 `Registered(false)` 走温和占用提示；
/// 已有非独占注册本身不会让独占注册报错（实测 macOS 27.3：独占注册返回 0 并接管按键）。
const K_EVENT_HOT_KEY_EXCLUSIVE: u32 = 1 << 0;
const EVENT_HOT_KEY_EXISTS_ERR: i32 = -9878;

/// 传给 `RegisterEventHotKey` 的选项：始终申请独占注册。
fn register_options() -> u32 {
    K_EVENT_HOT_KEY_EXCLUSIVE
}

/// 归类系统注册结果：`noErr` 且拿到非空 `EventHotKeyRef` 才算成功。
fn classify_register(status: i32, has_ref: bool) -> Result<(), i32> {
    if status == 0 && has_ref {
        Ok(())
    } else if status == 0 {
        Err(-1)
    } else {
        Err(status)
    }
}

/// 注册结果 → 回传 UI 的事件：成功为 `Registered(true)`，冲突/失败一律 `Registered(false)`。
fn registration_event(result: &Result<usize, i32>) -> HotkeyEvent {
    HotkeyEvent::Registered(result.is_ok())
}

static HANDLER_INSTALLED: AtomicBool = AtomicBool::new(false);
static ACTIVE_ID: AtomicU32 = AtomicU32::new(0);
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

static SENDER: OnceLock<Mutex<Option<async_channel::Sender<HotkeyEvent>>>> = OnceLock::new();

fn sender_slot() -> &'static Mutex<Option<async_channel::Sender<HotkeyEvent>>> {
    SENDER.get_or_init(|| Mutex::new(None))
}

/// 清空回调发送端（退出或停用后不再向旧通道投递）。
pub(super) fn clear_sender() {
    if let Some(slot) = SENDER.get() {
        if let Ok(mut guard) = slot.lock() {
            *guard = None;
        }
    }
}

/// 已注册热键凭据；Drop 时在主线程注销并释放 Carbon 引用。
pub(super) struct MacHotkey {
    hotkey_ref: usize,
    id: u32,
}

impl Drop for MacHotkey {
    fn drop(&mut self) {
        let raw = std::mem::replace(&mut self.hotkey_ref, 0);
        if raw == 0 {
            return;
        }
        let id = self.id;
        let _ = run_on_main(move || {
            let status = unsafe { unregister_raw(raw) };
            let _ = ACTIVE_ID.compare_exchange(id, 0, Ordering::SeqCst, Ordering::SeqCst);
            status
        });
    }
}

/// 在主线程安装事件处理器并注册热键；结果通过 `HotkeyEvent::Registered` 回传。
pub(super) fn register(
    tx: async_channel::Sender<HotkeyEvent>,
    modifiers: u32,
    key_code: u32,
) -> Option<MacHotkey> {
    run_on_main(move || {
        if !ensure_handler_installed() {
            let _ = tx.try_send(HotkeyEvent::Registered(false));
            return None;
        }
        if let Ok(mut guard) = sender_slot().lock() {
            *guard = Some(tx.clone());
        }
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst).max(1);
        let result = unsafe { register_raw(key_code, modifiers, id) };
        match result {
            Ok(hotkey_ref) => {
                ACTIVE_ID.store(id, Ordering::SeqCst);
                let _ = tx.try_send(registration_event(&Ok(hotkey_ref)));
                Some(MacHotkey { hotkey_ref, id })
            }
            Err(status) => {
                let _ = tx.try_send(registration_event(&Err(status)));
                None
            }
        }
    })
}

/// 在主线程安装应用级热键事件处理器（进程内仅一次）。
pub(super) fn ensure_handler_installed() -> bool {
    if HANDLER_INSTALLED.load(Ordering::SeqCst) {
        return true;
    }
    let spec = EventTypeSpec {
        event_class: K_EVENT_CLASS_KEYBOARD,
        event_kind: K_EVENT_HOT_KEY_PRESSED,
    };
    let mut handler_ref: *mut c_void = std::ptr::null_mut();
    let status = unsafe {
        // Carbon 头文件中的 InstallApplicationEventHandler 宏即
        // `InstallEventHandler(GetApplicationEventTarget(), ...)`。
        InstallEventHandler(
            GetApplicationEventTarget(),
            hotkey_callback,
            1,
            &spec,
            std::ptr::null_mut(),
            &mut handler_ref,
        )
    };
    if status == 0 {
        HANDLER_INSTALLED.store(true, Ordering::SeqCst);
        true
    } else {
        false
    }
}

/// Carbon 热键按下回调：只做非阻塞唤醒，不碰剪贴板、不阻塞主线程、不抢焦点。
unsafe extern "C" fn hotkey_callback(
    _call_ref: *mut c_void,
    event: *mut c_void,
    _user_data: *mut c_void,
) -> i32 {
    let mut hotkey_id = EventHotKeyID {
        signature: 0,
        id: 0,
    };
    let status = unsafe {
        GetEventParameter(
            event,
            K_EVENT_PARAM_DIRECT_OBJECT,
            TYPE_EVENT_HOTKEY_ID,
            std::ptr::null_mut(),
            std::mem::size_of::<EventHotKeyID>(),
            std::ptr::null_mut(),
            (&mut hotkey_id as *mut EventHotKeyID).cast(),
        )
    };
    if status != 0 || hotkey_id.signature != HOTKEY_SIGNATURE {
        return 0;
    }
    if ACTIVE_ID.load(Ordering::SeqCst) != hotkey_id.id {
        return 0;
    }
    if let Ok(guard) = sender_slot().lock() {
        if let Some(tx) = guard.as_ref() {
            let _ = tx.try_send(HotkeyEvent::Pressed);
        }
    }
    0
}

/// 直接在当前线程注册（调用方负责保证主线程；仅主线程真实设备验证调用）。
unsafe fn register_raw(key_code: u32, modifiers: u32, id: u32) -> Result<usize, i32> {
    let mut raw: *mut c_void = std::ptr::null_mut();
    let status = unsafe {
        RegisterEventHotKey(
            key_code,
            modifiers,
            EventHotKeyID {
                signature: HOTKEY_SIGNATURE,
                id,
            },
            GetApplicationEventTarget(),
            register_options(),
            &mut raw,
        )
    };
    classify_register(status, !raw.is_null()).map(|()| raw as usize)
}

/// 直接在当前线程注销（调用方负责保证主线程）。
unsafe fn unregister_raw(raw: usize) -> i32 {
    if raw == 0 {
        return -1;
    }
    unsafe { UnregisterEventHotKey(raw as *mut c_void) }
}

fn is_main_thread() -> bool {
    unsafe { pthread_main_np() != 0 }
}

/// 确保闭包在主线程执行并等待结果（已在主线程时直接内联，避免自等死锁）。
fn run_on_main<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    if is_main_thread() {
        return work();
    }
    let result: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));
    let result_in = Arc::clone(&result);
    let boxed: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(move || {
        let value = work();
        *result_in.lock().unwrap_or_else(|e| e.into_inner()) = Some(value);
    }));
    let context = Box::into_raw(boxed) as *mut c_void;
    unsafe {
        let main_queue = std::ptr::addr_of!(_dispatch_main_q).cast_mut().cast::<c_void>();
        dispatch_sync_f(main_queue, context, dispatch_trampoline);
    }
    result
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .expect("主线程任务必须写回结果")
}

unsafe extern "C" fn dispatch_trampoline(context: *mut c_void) {
    let work = unsafe { Box::from_raw(context as *mut Box<dyn FnOnce() + Send>) };
    work();
}

#[cfg(test)]
mod tests {
    use super::super::{MAC_MOD_CONTROL, MAC_MOD_OPTION, MAC_MOD_SHIFT};
    use super::{
        classify_register, ensure_handler_installed, is_main_thread, register_options,
        register_raw, registration_event, unregister_raw, EVENT_HOT_KEY_EXISTS_ERR,
        K_EVENT_HOT_KEY_EXCLUSIVE,
    };
    use crate::hotkey::HotkeyEvent;

    #[test]
    fn register_options_request_exclusive_hotkey() {
        // 与 SDK CarbonEvents.h 对齐：kEventHotKeyExclusive = (1 << 0)，不为 0。
        assert_eq!(K_EVENT_HOT_KEY_EXCLUSIVE, 1 << 0);
        assert_eq!(register_options(), K_EVENT_HOT_KEY_EXCLUSIVE);
        assert_ne!(register_options() & K_EVENT_HOT_KEY_EXCLUSIVE, 0);
    }

    #[test]
    fn register_status_maps_conflict_to_registered_false_event() {
        assert_eq!(classify_register(0, true), Ok(()));
        assert_eq!(classify_register(0, false), Err(-1), "缺少 EventHotKeyRef 视为失败");
        assert_eq!(
            classify_register(EVENT_HOT_KEY_EXISTS_ERR, false),
            Err(EVENT_HOT_KEY_EXISTS_ERR)
        );
        assert_eq!(EVENT_HOT_KEY_EXISTS_ERR, -9878);
        let ok: Result<usize, i32> = Ok(0x1234);
        assert!(matches!(
            registration_event(&ok),
            HotkeyEvent::Registered(true)
        ));
        let conflict: Result<usize, i32> = Err(EVENT_HOT_KEY_EXISTS_ERR);
        assert!(matches!(
            registration_event(&conflict),
            HotkeyEvent::Registered(false)
        ));
        let other_failure: Result<usize, i32> = Err(-50);
        assert!(matches!(
            registration_event(&other_failure),
            HotkeyEvent::Registered(false)
        ));
    }

    /// 真实调用系统 `RegisterEventHotKey` / `UnregisterEventHotKey`：
    /// 重复注册必须被系统判冲突，注销后必须能立即重新注册成功。
    /// 仅主线程 + WindowServer 环境可跑（默认单测跳过，避免无头 CI 失败）。
    #[test]
    #[ignore = "requires macOS main thread + WindowServer"]
    fn real_carbon_register_conflicts_and_unregister_releases() {
        assert!(
            is_main_thread(),
            "真实 Carbon 热键回归必须在 macOS 主线程执行（请用主线程真机验证入口）"
        );
        struct Guard(Option<usize>);
        impl Drop for Guard {
            fn drop(&mut self) {
                if let Some(raw) = self.0.take() {
                    unsafe {
                        let _ = unregister_raw(raw);
                    }
                }
            }
        }
        assert!(ensure_handler_installed(), "Carbon 事件处理器应安装成功");
        let modifiers = MAC_MOD_CONTROL | MAC_MOD_OPTION | MAC_MOD_SHIFT;
        let key_code = 0x32; // kVK_ANSI_Grave：极冷门组合，避免撞到用户已占快捷键。

        let raw = unsafe { register_raw(key_code, modifiers, 9001) }
            .expect("测试热键应能注册到系统");
        let mut guard = Guard(Some(raw));
        let duplicate = unsafe { register_raw(key_code, modifiers, 9002) };
        assert_eq!(
            duplicate,
            Err(EVENT_HOT_KEY_EXISTS_ERR),
            "同一组合键重复独占注册必须返回 eventHotKeyExistsErr"
        );

        assert_eq!(unsafe { unregister_raw(raw) }, 0, "注销应返回 noErr");
        guard.0 = None;

        let raw2 = unsafe { register_raw(key_code, modifiers, 9003) }
            .expect("注销后同一组合键应可重新注册");
        let mut guard2 = Guard(Some(raw2));
        assert_eq!(unsafe { unregister_raw(raw2) }, 0, "再次注销应返回 noErr");
        guard2.0 = None;
    }
}
