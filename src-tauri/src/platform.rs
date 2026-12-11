use crate::data::{Action, SendKey};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Target {
    pub hwnd: String,
    pub pid: u32,
    pub title: String,
    pub process: String,
    pub bound: bool,
}
#[derive(Clone, Debug)]
pub struct Binding {
    pub runtime_id: Vec<i32>,
}
pub struct ExecutionResult {
    pub message: String,
    pub binding: Option<Binding>,
}

#[cfg(windows)]
mod win {
    use super::*;
    use crate::input::{self, Candidate, InputKind};
    use std::{
        ffi::c_void,
        mem::size_of,
        path::Path,
        thread,
        time::{Duration, Instant},
    };
    use windows::core::Interface;
    use windows::Win32::{
        Foundation::HWND,
        System::{
            Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            Variant::VARIANT,
        },
        UI::Accessibility::*,
    };

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeyboardInput {
        vk: u16,
        scan: u16,
        flags: u32,
        time: u32,
        extra: usize,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MouseInput {
        dx: i32,
        dy: i32,
        data: u32,
        flags: u32,
        time: u32,
        extra: usize,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    union InputUnion {
        keyboard: KeyboardInput,
        mouse: MouseInput,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Input {
        kind: u32,
        input: InputUnion,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            callback: Option<unsafe extern "system" fn(isize, isize) -> i32>,
            param: isize,
        ) -> i32;
        fn IsWindow(hwnd: isize) -> i32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn GetWindowTextLengthW(hwnd: isize) -> i32;
        fn GetWindowTextW(hwnd: isize, text: *mut u16, count: i32) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindow(hwnd: isize, command: u32) -> isize;
        fn GetForegroundWindow() -> isize;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn ShowWindow(hwnd: isize, command: i32) -> i32;
        fn SendInput(count: u32, inputs: *const Input, size: i32) -> u32;
        fn GetAsyncKeyState(key: i32) -> i16;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(handle: isize) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn QueryFullProcessImageNameW(
            handle: isize,
            flags: u32,
            name: *mut u16,
            size: *mut u32,
        ) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn OleInitialize(reserved: *mut c_void) -> i32;
        fn OleUninitialize();
    }
    #[link(name = "oleaut32")]
    unsafe extern "system" {
        fn SafeArrayGetLBound(array: *const c_void, dimension: u32, bound: *mut i32) -> i32;
        fn SafeArrayGetUBound(array: *const c_void, dimension: u32, bound: *mut i32) -> i32;
        fn SafeArrayGetElement(array: *const c_void, index: *const i32, value: *mut c_void) -> i32;
        fn SafeArrayDestroy(array: *const c_void) -> i32;
    }
    fn automation_error(error: impl std::fmt::Display) -> String {
        format!("无法访问目标输入框：{error}。请确认目标聊天已打开，并检查目标应用权限后重试。")
    }
    struct Apartment;
    impl Apartment {
        fn init() -> Result<Self, String> {
            let result = unsafe { OleInitialize(std::ptr::null_mut()) };
            if result < 0 {
                return Err(format!("初始化 Windows 自动化失败：0x{result:08x}"));
            }
            Ok(Self)
        }
    }
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                OleUninitialize();
            }
        }
    }
    fn automation() -> Result<IUIAutomation, String> {
        unsafe {
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(automation_error)
        }
    }
    fn handle(target: &Target) -> Result<isize, String> {
        let value = target.hwnd.parse::<isize>().map_err(|_| "目标窗口无效。")?;
        let mut pid = 0;
        unsafe {
            if IsWindow(value) == 0 {
                return Err("目标窗口已关闭，请重新选择。".into());
            }
            GetWindowThreadProcessId(value, &mut pid);
        }
        if pid != target.pid {
            return Err("目标窗口已变化，请重新选择。".into());
        }
        Ok(value)
    }
    fn title(hwnd: isize) -> String {
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 || len > 32768 {
                return String::new();
            }
            let mut text = vec![0u16; len as usize + 1];
            let read = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32);
            String::from_utf16_lossy(&text[..read.max(0) as usize])
        }
    }
    fn process_name(pid: u32) -> String {
        unsafe {
            let process = OpenProcess(0x1000, 0, pid);
            if process == 0 {
                return "Windows 应用".into();
            }
            let mut buffer = vec![0u16; 32768];
            let mut len = buffer.len() as u32;
            let success = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len);
            CloseHandle(process);
            if success == 0 {
                return "Windows 应用".into();
            }
            let full = String::from_utf16_lossy(&buffer[..len as usize]);
            Path::new(&full)
                .file_name()
                .map(|v| v.to_string_lossy().into_owned())
                .unwrap_or(full)
        }
    }
    unsafe extern "system" fn enum_window(hwnd: isize, param: isize) -> i32 {
        if unsafe { IsWindowVisible(hwnd) } == 0 || unsafe { GetWindow(hwnd, 4) } != 0 {
            return 1;
        }
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == unsafe { GetCurrentProcessId() } || pid == 0 {
            return 1;
        }
        let text = title(hwnd);
        if text.trim().is_empty() {
            return 1;
        }
        let results = unsafe { &mut *(param as *mut Vec<Target>) };
        results.push(Target {
            hwnd: hwnd.to_string(),
            pid,
            title: text,
            process: process_name(pid),
            bound: false,
        });
        1
    }
    pub fn list_targets() -> Vec<Target> {
        let mut results = Vec::new();
        unsafe {
            EnumWindows(Some(enum_window), &mut results as *mut _ as isize);
        }
        results
    }
    pub fn foreground_target() -> Option<Target> {
        let hwnd = unsafe { GetForegroundWindow() }.to_string();
        let windows = list_targets();
        windows
            .iter()
            .find(|w| w.hwnd == hwnd && w.process.to_lowercase().contains("codex"))
            .cloned()
            .or_else(|| {
                windows
                    .into_iter()
                    .find(|w| w.process.to_lowercase().contains("codex"))
            })
    }
    pub fn validate_target(target: &Target) -> Result<(), String> {
        handle(target).map(|_| ())
    }
    pub fn foreground(target: &Target) -> Result<(), String> {
        let hwnd = handle(target)?;
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, 9);
            }
            if GetForegroundWindow() != hwnd && SetForegroundWindow(hwnd) == 0 {
                return Err("Windows 未允许切换到目标窗口，请先点击一次目标窗口再重试。".into());
            }
        }
        Ok(())
    }
    fn runtime_id(element: &IUIAutomationElement) -> Result<Vec<i32>, String> {
        unsafe {
            let array = element.GetRuntimeId().map_err(automation_error)?;
            if array.is_null() {
                return Err("输入框未提供可绑定的标识。".into());
            }
            let mut lower = 0;
            let mut upper = -1;
            let low = SafeArrayGetLBound(array.cast(), 1, &mut lower);
            let high = SafeArrayGetUBound(array.cast(), 1, &mut upper);
            if low < 0 || high < 0 || upper < lower || upper - lower > 256 {
                SafeArrayDestroy(array.cast());
                return Err("输入框标识不可用，将在操作时自动重新查找。".into());
            }
            let mut values = Vec::new();
            for index in lower..=upper {
                let mut item = 0i32;
                if SafeArrayGetElement(array.cast(), &index, (&mut item as *mut i32).cast()) < 0 {
                    SafeArrayDestroy(array.cast());
                    return Err("无法读取输入框标识。".into());
                }
                values.push(item);
            }
            SafeArrayDestroy(array.cast());
            Ok(values)
        }
    }
    fn is_editable(element: &IUIAutomationElement) -> bool {
        unsafe {
            let kind = element.CurrentControlType().ok();
            let is_input =
                kind == Some(UIA_EditControlTypeId) || kind == Some(UIA_DocumentControlTypeId);
            is_input
                && element.CurrentIsEnabled().is_ok_and(|v| v.as_bool())
                && element
                    .CurrentIsKeyboardFocusable()
                    .is_ok_and(|v| v.as_bool())
                && element.CurrentIsOffscreen().is_ok_and(|v| !v.as_bool())
                && element.CurrentIsPassword().is_ok_and(|v| !v.as_bool())
        }
    }
    fn find_input(
        client: &IUIAutomation,
        target: &Target,
        binding: Option<&Binding>,
    ) -> Result<(IUIAutomationElement, Option<Binding>), String> {
        unsafe {
            let hwnd = handle(target)?;
            let root = client
                .ElementFromHandle(HWND(hwnd as *mut c_void))
                .map_err(automation_error)?;
            let edits = client
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_EditControlTypeId.0),
                )
                .map_err(automation_error)?;
            let documents = client
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_DocumentControlTypeId.0),
                )
                .map_err(automation_error)?;
            let condition = client
                .CreateOrCondition(&edits, &documents)
                .map_err(automation_error)?;
            let elements = root
                .FindAll(TreeScope_Descendants, &condition)
                .map_err(automation_error)?;
            let count = elements.Length().map_err(automation_error)?.min(2000);
            let mut candidates = Vec::new();
            let mut inputs = Vec::new();
            for index in 0..count {
                let Ok(element) = elements.GetElement(index) else {
                    continue;
                };
                if !is_editable(&element) {
                    continue;
                }
                let value = element
                    .GetCurrentPattern(UIA_ValuePatternId)
                    .and_then(|pattern| pattern.cast::<IUIAutomationValuePattern>())
                    .ok();
                candidates.push(Candidate {
                    runtime_id: runtime_id(&element).ok(),
                    kind: if element.CurrentControlType().ok() == Some(UIA_EditControlTypeId) {
                        InputKind::Edit
                    } else {
                        InputKind::Document
                    },
                    name: element.CurrentName().unwrap_or_default().to_string(),
                    automation_id: element
                        .CurrentAutomationId()
                        .unwrap_or_default()
                        .to_string(),
                    help_text: element.CurrentHelpText().unwrap_or_default().to_string(),
                    class_name: element.CurrentClassName().unwrap_or_default().to_string(),
                    read_only: value.as_ref().is_some_and(|pattern| {
                        pattern
                            .CurrentIsReadOnly()
                            .is_ok_and(|value| value.as_bool())
                    }),
                    has_value_pattern: value.is_some(),
                    has_text_edit_pattern: element.GetCurrentPattern(UIA_TextEditPatternId).is_ok(),
                    focused: element
                        .CurrentHasKeyboardFocus()
                        .is_ok_and(|value| value.as_bool()),
                });
                inputs.push(element);
            }
            let index = input::choose(
                &candidates,
                binding.map(|bound| bound.runtime_id.as_slice()),
            )?;
            let binding = candidates[index]
                .runtime_id
                .clone()
                .map(|runtime_id| Binding { runtime_id });
            Ok((inputs.swap_remove(index), binding))
        }
    }
    fn modifiers_released() -> Result<(), String> {
        let started = Instant::now();
        while [0x10, 0x11, 0x12, 0x5B, 0x5C]
            .iter()
            .any(|&key| unsafe { GetAsyncKeyState(key) } < 0)
        {
            if started.elapsed() > Duration::from_millis(1800) {
                return Err("请松开 Ctrl、Alt、Shift 和 Win 键后再试。".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }
    fn key(vk: u16, up: bool) -> Input {
        Input {
            kind: 1,
            input: InputUnion {
                keyboard: KeyboardInput {
                    vk,
                    scan: 0,
                    flags: if up { 2 } else { 0 },
                    time: 0,
                    extra: 0,
                },
            },
        }
    }
    fn keys(inputs: &[Input]) -> Result<(), String> {
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<Input>() as i32,
            )
        };
        if sent != inputs.len() as u32 {
            return Err("Windows 未能完整发送按键。请检查目标应用是否以管理员身份运行。".into());
        }
        Ok(())
    }
    fn verify_focus(
        client: &IUIAutomation,
        target: &Target,
        input: &IUIAutomationElement,
    ) -> Result<(), String> {
        if unsafe { GetForegroundWindow() } != handle(target)? {
            return Err("目标窗口已失去焦点，已停止输入。".into());
        }
        let focused = unsafe { client.GetFocusedElement().map_err(automation_error)? };
        if !unsafe {
            client
                .CompareElements(&focused, input)
                .map_err(automation_error)?
        }
        .as_bool()
        {
            return Err("输入焦点发生变化，已停止输入。".into());
        }
        Ok(())
    }
    fn focus_input(
        client: &IUIAutomation,
        target: &Target,
        input: &IUIAutomationElement,
    ) -> Result<(), String> {
        unsafe {
            input.SetFocus().map_err(automation_error)?;
        }
        thread::sleep(Duration::from_millis(70));
        verify_focus(client, target, input)
    }
    pub fn execute(
        target: &Target,
        binding: Option<&Binding>,
        text: &str,
        action: Action,
        send_key: SendKey,
    ) -> Result<ExecutionResult, String> {
        let _apartment = Apartment::init()?;
        modifiers_released()?;
        foreground(target)?;
        thread::sleep(Duration::from_millis(100));
        let client = automation()?;
        let (mut input, mut binding) = find_input(&client, target, binding)?;
        if focus_input(&client, target, &input).is_err() {
            // The provider can rebuild the editor between discovery and focusing.
            // Rediscover once before issuing any keyboard input.
            (input, binding) = find_input(&client, target, None)?;
            focus_input(&client, target, &input)?;
        }
        let mut clipboard = crate::clipboard::ClipboardSnapshot::paste_text(text)?;
        let result = (|| {
            modifiers_released()?;
            verify_focus(&client, target, &input)?;
            keys(&[
                key(0x11, false),
                key(0x56, false),
                key(0x56, true),
                key(0x11, true),
            ])?;
            // Rich editors can expose the whole document or stale text through UIA.
            // Allow paste handling to run without treating that text as a draft or a gate.
            thread::sleep(Duration::from_millis(300));
            if action == Action::Insert {
                return Ok(ExecutionResult {
                    message: "已填入目标输入框，尚未发送".into(),
                    binding,
                });
            }
            modifiers_released()?;
            verify_focus(&client, target, &input)?;
            match send_key {
                SendKey::Enter => keys(&[key(0x0D, false), key(0x0D, true)])?,
                SendKey::CtrlEnter => keys(&[
                    key(0x11, false),
                    key(0x0D, false),
                    key(0x0D, true),
                    key(0x11, true),
                ])?,
            }
            thread::sleep(Duration::from_millis(100));
            Ok(ExecutionResult {
                message: "已填入并触发发送".into(),
                binding,
            })
        })();
        clipboard.finish(result)
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn keyboard_input_abi_matches_windows() {
            assert_eq!(
                size_of::<Input>(),
                if cfg!(target_pointer_width = "64") {
                    40
                } else {
                    28
                }
            );
        }
    }
}
#[cfg(windows)]
pub use win::{execute, foreground_target, list_targets, validate_target};

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use crate::input::{self, Candidate, InputKind};
    use std::{
        collections::{HashSet, VecDeque},
        ffi::{c_char, c_void, CStr},
        hash::{DefaultHasher, Hash, Hasher},
        mem::transmute,
        ptr, thread,
        time::{Duration, Instant},
    };

    const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const CF_NUMBER_SINT32_TYPE: isize = 3;
    const CF_NUMBER_SINT64_TYPE: isize = 4;

    const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: u32 = 1 << 0;
    const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
    const K_CG_HID_EVENT_TAP: u32 = 0;
    const K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION: i32 = 0;
    const K_CG_EVENT_SOURCE_STATE_HID_SYSTEM: i32 = 1;

    const K_CG_EVENT_FLAG_MASK_SHIFT: u64 = 0x0002_0000;
    const K_CG_EVENT_FLAG_MASK_CONTROL: u64 = 0x0004_0000;
    const K_CG_EVENT_FLAG_MASK_ALTERNATE: u64 = 0x0008_0000;
    const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x0010_0000;

    const K_VK_ANSI_V: u16 = 0x09;
    const K_VK_RETURN: u16 = 0x24;

    const K_AX_ERROR_SUCCESS: i32 = 0;
    const NS_APP_ACTIVATE_ALL_AND_IGNORING_OTHERS: usize = (1 << 0) | (1 << 1);

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: *const c_void;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFRelease(cf: *const c_void);
        fn CFRetain(cf: *const c_void) -> *const c_void;
        fn CFEqual(a: *const c_void, b: *const c_void) -> u8;
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFArrayGetTypeID() -> usize;
        fn CFDictionaryGetTypeID() -> usize;
        fn CFBooleanGetValue(b: *const c_void) -> u8;
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external_representation: u8,
        ) -> *const c_void;
        fn CFStringGetLength(s: *const c_void) -> isize;
        fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
        fn CFStringGetCString(
            s: *const c_void,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFNumberGetValue(num: *const c_void, the_type: isize, value_ptr: *mut c_void) -> u8;
        fn CFArrayGetCount(arr: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(arr: *const c_void, index: isize) -> *const c_void;
        fn CFDictionaryCreate(
            alloc: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *const c_void;
        fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        static kCGWindowNumber: *const c_void;
        static kCGWindowLayer: *const c_void;
        static kCGWindowOwnerPID: *const c_void;
        static kCGWindowOwnerName: *const c_void;
        static kCGWindowName: *const c_void;
        fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> *const c_void;
        fn CGEventSourceCreate(state_id: i32) -> *const c_void;
        fn CGEventSourceFlagsState(state_id: i32) -> u64;
        fn CGEventCreateKeyboardEvent(
            source: *const c_void,
            virtual_key: u16,
            key_down: bool,
        ) -> *const c_void;
        fn CGEventSetFlags(event: *const c_void, flags: u64);
        fn CGEventPost(tap: u32, event: *const c_void);
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        static kAXTrustedCheckOptionPrompt: *const c_void;
        fn AXIsProcessTrusted() -> u8;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
        fn AXUIElementCreateApplication(pid: i32) -> *const c_void;
        fn AXUIElementCopyAttributeValue(
            element: *const c_void,
            attribute: *const c_void,
            value: *mut *const c_void,
        ) -> i32;
        fn AXUIElementIsAttributeSettable(
            element: *const c_void,
            attribute: *const c_void,
            settable: *mut u8,
        ) -> i32;
        fn AXUIElementSetAttributeValue(
            element: *const c_void,
            attribute: *const c_void,
            value: *const c_void,
        ) -> i32;
        fn AXUIElementPerformAction(element: *const c_void, action: *const c_void) -> i32;
    }

    #[link(name = "AppKit", kind = "framework")]
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    struct AutoreleasePool(*mut c_void);
    impl AutoreleasePool {
        fn new() -> Self {
            Self(unsafe { objc_autoreleasePoolPush() })
        }
    }
    impl Drop for AutoreleasePool {
        fn drop(&mut self) {
            unsafe { objc_autoreleasePoolPop(self.0) };
        }
    }

    struct CfRef(*const c_void);
    impl CfRef {
        fn from_owned(ptr: *const c_void) -> Option<Self> {
            if ptr.is_null() {
                None
            } else {
                Some(Self(ptr))
            }
        }
        fn retain(ptr: *const c_void) -> Option<Self> {
            if ptr.is_null() {
                None
            } else {
                Some(Self(unsafe { CFRetain(ptr) }))
            }
        }
    }
    impl Clone for CfRef {
        fn clone(&self) -> Self {
            Self(unsafe { CFRetain(self.0) })
        }
    }
    impl Drop for CfRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn cf_string(value: &str) -> Option<CfRef> {
        CfRef::from_owned(unsafe {
            CFStringCreateWithBytes(
                ptr::null(),
                value.as_ptr(),
                value.len() as isize,
                CF_STRING_ENCODING_UTF8,
                0,
            )
        })
    }

    fn read_cf_string(ptr: *const c_void) -> Option<String> {
        if ptr.is_null() || unsafe { CFGetTypeID(ptr) != CFStringGetTypeID() } {
            return None;
        }
        let len = unsafe { CFStringGetLength(ptr) };
        if len <= 0 {
            return Some(String::new());
        }
        let max_size = unsafe { CFStringGetMaximumSizeForEncoding(len, CF_STRING_ENCODING_UTF8) };
        if max_size < 0 {
            return None;
        }
        let mut buf = vec![0u8; max_size as usize + 1];
        let ok = unsafe {
            CFStringGetCString(
                ptr,
                buf.as_mut_ptr().cast(),
                buf.len() as isize,
                CF_STRING_ENCODING_UTF8,
            )
        };
        if ok == 0 {
            return None;
        }
        Some(
            unsafe { CStr::from_ptr(buf.as_ptr().cast()) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    fn read_cf_i64(ptr: *const c_void) -> Option<i64> {
        if ptr.is_null() || unsafe { CFGetTypeID(ptr) != CFNumberGetTypeID() } {
            return None;
        }
        let mut value: i64 = 0;
        if unsafe { CFNumberGetValue(ptr, CF_NUMBER_SINT64_TYPE, (&mut value as *mut i64).cast()) }
            != 0
        {
            return Some(value);
        }
        let mut small: i32 = 0;
        if unsafe { CFNumberGetValue(ptr, CF_NUMBER_SINT32_TYPE, (&mut small as *mut i32).cast()) }
            != 0
        {
            return Some(small as i64);
        }
        None
    }

    fn read_cf_bool(ptr: *const c_void) -> Option<bool> {
        if ptr.is_null() || unsafe { CFGetTypeID(ptr) != CFBooleanGetTypeID() } {
            return None;
        }
        Some(unsafe { CFBooleanGetValue(ptr) != 0 })
    }

    unsafe fn cls(name: &[u8]) -> *mut c_void {
        unsafe { objc_getClass(name.as_ptr().cast()) }
    }
    unsafe fn sel(name: &[u8]) -> *mut c_void {
        unsafe { sel_registerName(name.as_ptr().cast()) }
    }
    unsafe fn msg0(obj: *mut c_void, selector: *mut c_void) -> *mut c_void {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            unsafe { transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, selector) }
    }
    unsafe fn msg0_i32(obj: *mut c_void, selector: *mut c_void) -> i32 {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32 =
            unsafe { transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, selector) }
    }
    unsafe fn msg0_u8(obj: *mut c_void, selector: *mut c_void) -> u8 {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void) -> u8 =
            unsafe { transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, selector) }
    }
    unsafe fn msg1_i32(obj: *mut c_void, selector: *mut c_void, arg: i32) -> *mut c_void {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void, i32) -> *mut c_void =
            unsafe { transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, selector, arg) }
    }
    unsafe fn msg1_usize_u8(obj: *mut c_void, selector: *mut c_void, arg: usize) -> u8 {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> u8 =
            unsafe { transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, selector, arg) }
    }

    fn running_app(pid: u32) -> Option<*mut c_void> {
        let app = unsafe {
            msg1_i32(
                cls(b"NSRunningApplication\0"),
                sel(b"runningApplicationWithProcessIdentifier:\0"),
                pid as i32,
            )
        };
        if app.is_null() {
            return None;
        }
        if unsafe { msg0_u8(app, sel(b"isTerminated\0")) } != 0 {
            return None;
        }
        Some(app)
    }

    fn frontmost_pid() -> Option<u32> {
        let _pool = AutoreleasePool::new();
        let workspace = unsafe { msg0(cls(b"NSWorkspace\0"), sel(b"sharedWorkspace\0")) };
        if workspace.is_null() {
            return None;
        }
        let app = unsafe { msg0(workspace, sel(b"frontmostApplication\0")) };
        if app.is_null() {
            return None;
        }
        let pid = unsafe { msg0_i32(app, sel(b"processIdentifier\0")) };
        (pid > 0).then_some(pid as u32)
    }

    fn ax_copy_attr(element: *const c_void, name: &str) -> Option<CfRef> {
        let attr = cf_string(name)?;
        let mut value: *const c_void = ptr::null();
        let err = unsafe { AXUIElementCopyAttributeValue(element, attr.0, &mut value) };
        if err != K_AX_ERROR_SUCCESS {
            return None;
        }
        CfRef::from_owned(value)
    }

    fn ax_string_attr(element: *const c_void, name: &str) -> String {
        ax_copy_attr(element, name)
            .and_then(|v| read_cf_string(v.0))
            .unwrap_or_default()
    }

    fn ax_string_list_attr(element: *const c_void, name: &str) -> String {
        let Some(value) = ax_copy_attr(element, name) else {
            return String::new();
        };
        if unsafe { CFGetTypeID(value.0) != CFArrayGetTypeID() } {
            return read_cf_string(value.0).unwrap_or_default();
        }
        let count = unsafe { CFArrayGetCount(value.0) }.min(32);
        let mut parts = Vec::new();
        for i in 0..count {
            let item = unsafe { CFArrayGetValueAtIndex(value.0, i) };
            if let Some(text) = read_cf_string(item) {
                if !text.trim().is_empty() {
                    parts.push(text);
                }
            }
        }
        parts.join(" ")
    }

    fn ax_bool_attr(element: *const c_void, name: &str) -> Option<bool> {
        ax_copy_attr(element, name).and_then(|v| read_cf_bool(v.0))
    }

    fn ax_is_settable(element: *const c_void, name: &str) -> bool {
        let Some(attr) = cf_string(name) else {
            return false;
        };
        let mut settable: u8 = 0;
        let err = unsafe { AXUIElementIsAttributeSettable(element, attr.0, &mut settable) };
        err == K_AX_ERROR_SUCCESS && settable != 0
    }

    fn ax_set_bool(element: *const c_void, name: &str) -> bool {
        let Some(attr) = cf_string(name) else {
            return false;
        };
        let err = unsafe { AXUIElementSetAttributeValue(element, attr.0, kCFBooleanTrue) };
        err == K_AX_ERROR_SUCCESS
    }

    fn ax_perform(element: *const c_void, action: &str) -> bool {
        let Some(action_cf) = cf_string(action) else {
            return false;
        };
        let err = unsafe { AXUIElementPerformAction(element, action_cf.0) };
        err == K_AX_ERROR_SUCCESS
    }

    fn ensure_accessibility_permission() -> Result<(), String> {
        if unsafe { AXIsProcessTrusted() } != 0 {
            return Ok(());
        }
        unsafe {
            let keys = [kAXTrustedCheckOptionPrompt];
            let values = [kCFBooleanTrue];
            let options = CfRef::from_owned(CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                ptr::addr_of!(kCFTypeDictionaryKeyCallBacks),
                ptr::addr_of!(kCFTypeDictionaryValueCallBacks),
            ));
            if let Some(opts) = options {
                let _ = AXIsProcessTrustedWithOptions(opts.0);
            }
        }
        Err(
            "需要授予「辅助功能」权限。请在「系统设置 → 隐私与安全性 → 辅助功能」中允许 PromptDock 后重试。"
                .into(),
        )
    }

    fn ax_window_title_for_pid(pid: u32) -> Option<String> {
        if unsafe { AXIsProcessTrusted() } == 0 {
            return None;
        }
        let app = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid as i32) })?;
        for attr in ["AXFocusedWindow", "AXMainWindow"] {
            if let Some(win) = ax_copy_attr(app.0, attr) {
                let title = ax_string_attr(win.0, "AXTitle");
                if !title.trim().is_empty() {
                    return Some(title);
                }
            }
        }
        None
    }

    pub fn list_targets() -> Vec<Target> {
        let mut results = Vec::new();
        let current_pid = std::process::id();
        let Some(array) = CfRef::from_owned(unsafe {
            CGWindowListCopyWindowInfo(
                K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS,
                0,
            )
        }) else {
            return results;
        };
        if unsafe { CFGetTypeID(array.0) != CFArrayGetTypeID() } {
            return results;
        }
        let mut fallback_pids = HashSet::new();
        let count = unsafe { CFArrayGetCount(array.0) };
        for i in 0..count {
            let entry = unsafe { CFArrayGetValueAtIndex(array.0, i) };
            if entry.is_null() || unsafe { CFGetTypeID(entry) != CFDictionaryGetTypeID() } {
                continue;
            }
            let layer = read_cf_i64(unsafe { CFDictionaryGetValue(entry, kCGWindowLayer) });
            if layer != Some(0) {
                continue;
            }
            let Some(pid_i64) =
                read_cf_i64(unsafe { CFDictionaryGetValue(entry, kCGWindowOwnerPID) })
            else {
                continue;
            };
            if pid_i64 <= 0 || pid_i64 as u32 == current_pid {
                continue;
            }
            let pid = pid_i64 as u32;
            let Some(window_num) =
                read_cf_i64(unsafe { CFDictionaryGetValue(entry, kCGWindowNumber) })
            else {
                continue;
            };
            let process =
                read_cf_string(unsafe { CFDictionaryGetValue(entry, kCGWindowOwnerName) })
                    .unwrap_or_default();
            if process.trim().is_empty()
                || matches!(
                    process.as_str(),
                    "Window Server"
                        | "Dock"
                        | "Control Center"
                        | "Notification Center"
                        | "Spotlight"
                )
            {
                continue;
            }
            let raw_title = read_cf_string(unsafe { CFDictionaryGetValue(entry, kCGWindowName) })
                .unwrap_or_default();
            let title = if !raw_title.trim().is_empty() {
                raw_title
            } else {
                if !fallback_pids.insert(pid) {
                    continue;
                }
                ax_window_title_for_pid(pid).unwrap_or_else(|| process.clone())
            };
            results.push(Target {
                hwnd: window_num.to_string(),
                pid,
                title,
                process,
                bound: false,
            });
        }
        results
    }

    pub fn foreground_target() -> Option<Target> {
        let front = frontmost_pid();
        let windows = list_targets();
        front
            .and_then(|pid| {
                windows
                    .iter()
                    .find(|w| w.pid == pid && w.process.to_lowercase().contains("codex"))
                    .cloned()
            })
            .or_else(|| {
                windows
                    .into_iter()
                    .find(|w| w.process.to_lowercase().contains("codex"))
            })
    }

    pub fn validate_target(target: &Target) -> Result<(), String> {
        target
            .hwnd
            .parse::<u32>()
            .map_err(|_| "目标窗口无效。".to_string())?;
        let _pool = AutoreleasePool::new();
        if running_app(target.pid).is_none() {
            return Err("目标应用已退出，请重新选择窗口。".into());
        }
        Ok(())
    }

    fn activate_target(target: &Target, app_ax: &CfRef) -> Result<Option<CfRef>, String> {
        let _pool = AutoreleasePool::new();
        let app = running_app(target.pid).ok_or("目标应用已退出，请重新选择窗口。")?;
        let _ = unsafe {
            msg1_usize_u8(
                app,
                sel(b"activateWithOptions:\0"),
                NS_APP_ACTIVATE_ALL_AND_IGNORING_OTHERS,
            )
        };
        let _ = ax_set_bool(app_ax.0, "AXFrontmost");
        let window = find_ax_window(app_ax, target);
        if let Some(win) = &window {
            let _ = ax_set_bool(win.0, "AXMain");
            let _ = ax_perform(win.0, "AXRaise");
        }
        Ok(window)
    }

    fn find_ax_window(app_ax: &CfRef, target: &Target) -> Option<CfRef> {
        if let Some(windows) = ax_copy_attr(app_ax.0, "AXWindows") {
            if unsafe { CFGetTypeID(windows.0) == CFArrayGetTypeID() } {
                let count = unsafe { CFArrayGetCount(windows.0) };
                let mut first = None;
                for i in 0..count {
                    let win = unsafe { CFArrayGetValueAtIndex(windows.0, i) };
                    let Some(win_ref) = CfRef::retain(win) else {
                        continue;
                    };
                    if first.is_none() {
                        first = Some(win_ref.clone());
                    }
                    let title = ax_string_attr(win_ref.0, "AXTitle");
                    if !title.is_empty() && title == target.title {
                        return Some(win_ref);
                    }
                }
                if let Some(focused) = ax_copy_attr(app_ax.0, "AXFocusedWindow") {
                    return Some(focused);
                }
                if let Some(main) = ax_copy_attr(app_ax.0, "AXMainWindow") {
                    return Some(main);
                }
                return first;
            }
        }
        ax_copy_attr(app_ax.0, "AXFocusedWindow").or_else(|| ax_copy_attr(app_ax.0, "AXMainWindow"))
    }

    fn synthetic_runtime_id(
        pid: u32,
        role: &str,
        automation_id: &str,
        class_name: &str,
        name: &str,
    ) -> Option<Vec<i32>> {
        if automation_id.is_empty() && class_name.is_empty() && name.is_empty() {
            return None;
        }
        let mut hasher = DefaultHasher::new();
        pid.hash(&mut hasher);
        role.hash(&mut hasher);
        automation_id.hash(&mut hasher);
        class_name.hash(&mut hasher);
        name.hash(&mut hasher);
        let h = hasher.finish();
        Some(vec![pid as i32, (h >> 32) as i32, h as i32])
    }

    fn build_candidate(element: &CfRef, pid: u32) -> Option<Candidate> {
        let role = ax_string_attr(element.0, "AXRole");
        let subrole = ax_string_attr(element.0, "AXSubrole");
        if subrole == "AXSecureTextField" {
            return None;
        }
        let kind = match role.as_str() {
            "AXTextArea" | "AXTextField" | "AXComboBox" => InputKind::Edit,
            "AXWebArea" | "AXGroup" => {
                if ax_bool_attr(element.0, "AXEditable") == Some(true)
                    || ax_is_settable(element.0, "AXSelectedText")
                {
                    InputKind::Document
                } else {
                    return None;
                }
            }
            _ => return None,
        };
        if ax_bool_attr(element.0, "AXEnabled") == Some(false) {
            return None;
        }
        let value_settable = ax_is_settable(element.0, "AXValue");
        let text_edit_settable = ax_is_settable(element.0, "AXSelectedText");
        let editable_attr = ax_bool_attr(element.0, "AXEditable");
        let read_only = !value_settable && !text_edit_settable && editable_attr != Some(true);

        let title = ax_string_attr(element.0, "AXTitle");
        let description = ax_string_attr(element.0, "AXDescription");
        let name = if !description.trim().is_empty() {
            description
        } else {
            title
        };
        let dom_id = ax_string_attr(element.0, "AXDOMIdentifier");
        let ax_id = ax_string_attr(element.0, "AXIdentifier");
        let mut automation_id = if !dom_id.trim().is_empty() {
            dom_id
        } else {
            ax_id
        };
        if subrole == "AXSearchField" && !automation_id.to_lowercase().contains("search") {
            automation_id = if automation_id.is_empty() {
                "search".into()
            } else {
                format!("{automation_id} search")
            };
        }
        let placeholder = ax_string_attr(element.0, "AXPlaceholderValue");
        let help = ax_string_attr(element.0, "AXHelp");
        let help_text = format!("{placeholder} {help}").trim().to_owned();
        let class_name = ax_string_list_attr(element.0, "AXDOMClassList");
        let focused = ax_bool_attr(element.0, "AXFocused").unwrap_or(false);
        let runtime_id = synthetic_runtime_id(pid, &role, &automation_id, &class_name, &name);

        Some(Candidate {
            runtime_id,
            kind,
            name,
            automation_id,
            help_text,
            class_name,
            read_only,
            has_value_pattern: value_settable,
            has_text_edit_pattern: text_edit_settable,
            focused,
        })
    }

    fn find_input(
        app_ax: &CfRef,
        root: &CfRef,
        target: &Target,
        binding: Option<&Binding>,
    ) -> Result<(CfRef, Option<Binding>), String> {
        let mut candidates = Vec::new();
        let mut inputs: Vec<CfRef> = Vec::new();
        let mut add_if_candidate = |el: &CfRef| {
            if inputs
                .iter()
                .any(|existing| unsafe { CFEqual(existing.0, el.0) != 0 })
            {
                return;
            }
            if let Some(candidate) = build_candidate(el, target.pid) {
                candidates.push(candidate);
                inputs.push(el.clone());
            }
        };

        if let Some(focused) = ax_copy_attr(app_ax.0, "AXFocusedUIElement") {
            add_if_candidate(&focused);
        }

        let mut queue = VecDeque::new();
        queue.push_back((root.clone(), 0usize));
        let mut visited = 0usize;
        const MAX_VISITED: usize = 2500;
        const MAX_DEPTH: usize = 45;

        while let Some((node, depth)) = queue.pop_front() {
            if visited >= MAX_VISITED {
                break;
            }
            visited += 1;
            add_if_candidate(&node);
            if depth >= MAX_DEPTH {
                continue;
            }
            let Some(children) = ax_copy_attr(node.0, "AXChildren") else {
                continue;
            };
            if unsafe { CFGetTypeID(children.0) != CFArrayGetTypeID() } {
                continue;
            }
            let count = unsafe { CFArrayGetCount(children.0) }.min(256);
            for i in 0..count {
                let child = unsafe { CFArrayGetValueAtIndex(children.0, i) };
                if let Some(child_ref) = CfRef::retain(child) {
                    queue.push_back((child_ref, depth + 1));
                }
            }
        }

        let index = input::choose(
            &candidates,
            binding.map(|bound| bound.runtime_id.as_slice()),
        )?;
        let binding = candidates[index]
            .runtime_id
            .clone()
            .map(|runtime_id| Binding { runtime_id });
        Ok((inputs.swap_remove(index), binding))
    }

    fn is_same_or_descendant(candidate: &CfRef, ancestor: &CfRef) -> bool {
        if unsafe { CFEqual(candidate.0, ancestor.0) != 0 } {
            return true;
        }
        let mut current = candidate.clone();
        for _ in 0..6 {
            let Some(parent) = ax_copy_attr(current.0, "AXParent") else {
                break;
            };
            if unsafe { CFEqual(parent.0, ancestor.0) != 0 } {
                return true;
            }
            current = parent;
        }
        false
    }

    fn verify_focus(app_ax: &CfRef, target: &Target, input: &CfRef) -> Result<(), String> {
        if frontmost_pid() != Some(target.pid) {
            return Err("目标窗口已失去焦点，已停止输入。".into());
        }
        let Some(focused) = ax_copy_attr(app_ax.0, "AXFocusedUIElement") else {
            return Err("输入焦点发生变化，已停止输入。".into());
        };
        if !is_same_or_descendant(&focused, input) {
            return Err("输入焦点发生变化，已停止输入。".into());
        }
        Ok(())
    }

    fn focus_input(app_ax: &CfRef, target: &Target, input: &CfRef) -> Result<(), String> {
        let _ = ax_set_bool(input.0, "AXFocused");
        thread::sleep(Duration::from_millis(80));
        verify_focus(app_ax, target, input)
    }

    fn modifiers_released() -> Result<(), String> {
        let mask = K_CG_EVENT_FLAG_MASK_SHIFT
            | K_CG_EVENT_FLAG_MASK_CONTROL
            | K_CG_EVENT_FLAG_MASK_ALTERNATE
            | K_CG_EVENT_FLAG_MASK_COMMAND;
        let started = Instant::now();
        while (unsafe { CGEventSourceFlagsState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION) } & mask)
            != 0
        {
            if started.elapsed() > Duration::from_millis(1800) {
                return Err("请松开 Command、Control、Option 和 Shift 键后再试。".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn send_key(keycode: u16, flags: u64) -> Result<(), String> {
        let source =
            CfRef::from_owned(unsafe { CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM) });
        let source_ptr = source.as_ref().map_or(ptr::null(), |s| s.0);
        let down =
            CfRef::from_owned(unsafe { CGEventCreateKeyboardEvent(source_ptr, keycode, true) })
                .ok_or("无法创建 macOS 键盘按下事件。")?;
        let up =
            CfRef::from_owned(unsafe { CGEventCreateKeyboardEvent(source_ptr, keycode, false) })
                .ok_or("无法创建 macOS 键盘抬起事件。")?;
        unsafe {
            CGEventSetFlags(down.0, flags);
            CGEventSetFlags(up.0, flags);
            CGEventPost(K_CG_HID_EVENT_TAP, down.0);
            thread::sleep(Duration::from_millis(15));
            CGEventPost(K_CG_HID_EVENT_TAP, up.0);
        }
        Ok(())
    }

    pub fn execute(
        target: &Target,
        binding: Option<&Binding>,
        text: &str,
        action: Action,
        send_key_mode: SendKey,
    ) -> Result<ExecutionResult, String> {
        ensure_accessibility_permission()?;
        validate_target(target)?;
        modifiers_released()?;
        let app_ax = CfRef::from_owned(unsafe { AXUIElementCreateApplication(target.pid as i32) })
            .ok_or("无法访问目标应用的辅助功能接口。")?;
        // Wake up accessibility trees in Chromium / Electron / WebKit apps.
        let _ = ax_set_bool(app_ax.0, "AXManualAccessibility");
        let _ = ax_set_bool(app_ax.0, "AXEnhancedUserInterface");

        let window_ax = activate_target(target, &app_ax)?;
        thread::sleep(Duration::from_millis(140));
        let root = window_ax.as_ref().unwrap_or(&app_ax);

        let (mut input, mut binding) = find_input(&app_ax, root, target, binding)?;
        if focus_input(&app_ax, target, &input).is_err() {
            let window_ax = find_ax_window(&app_ax, target);
            let root = window_ax.as_ref().unwrap_or(&app_ax);
            (input, binding) = find_input(&app_ax, root, target, None)?;
            focus_input(&app_ax, target, &input)?;
        }

        let mut clipboard = crate::clipboard::ClipboardSnapshot::paste_text(text)?;
        let result = (|| {
            modifiers_released()?;
            verify_focus(&app_ax, target, &input)?;
            send_key(K_VK_ANSI_V, K_CG_EVENT_FLAG_MASK_COMMAND)?;
            thread::sleep(Duration::from_millis(300));
            if action == Action::Insert {
                return Ok(ExecutionResult {
                    message: "已填入目标输入框，尚未发送".into(),
                    binding,
                });
            }
            modifiers_released()?;
            verify_focus(&app_ax, target, &input)?;
            match send_key_mode {
                SendKey::Enter => send_key(K_VK_RETURN, 0)?,
                SendKey::CtrlEnter => send_key(K_VK_RETURN, K_CG_EVENT_FLAG_MASK_COMMAND)?,
            }
            thread::sleep(Duration::from_millis(100));
            Ok(ExecutionResult {
                message: "已填入并触发发送".into(),
                binding,
            })
        })();
        clipboard.finish(result)
    }
}

#[cfg(target_os = "macos")]
pub use mac::{execute, foreground_target, list_targets, validate_target};

#[cfg(not(any(windows, target_os = "macos")))]
pub fn list_targets() -> Vec<Target> {
    vec![]
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn foreground_target() -> Option<Target> {
    None
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn validate_target(_: &Target) -> Result<(), String> {
    Err("自动发送目前仅支持 Windows 和 macOS。".into())
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn execute(
    _: &Target,
    _: Option<&Binding>,
    _: &str,
    _: Action,
    _: SendKey,
) -> Result<ExecutionResult, String> {
    Err("自动发送目前仅支持 Windows 和 macOS。".into())
}
