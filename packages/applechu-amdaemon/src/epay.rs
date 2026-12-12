use std::ffi::{c_char, c_void};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, LoadLibraryA};

use applechu::amdaemon::EpayConfig;
use applechu::iohook::hook_table::{
    hook_table_apply, hook_table_apply_ordinals, null_module, HookSymbol, OrdinalHookSymbol,
};
use applechu::iohook::proc_addr;
use applechu::platform::reg_hook::{self, RegValue, HKEY_LOCAL_MACHINE};
use applechu::util::api::Api;

const THINCA_V1_DLL: &str = "ThincaPayment.dll";
const THINCA_V2_DLL: &str = "thincapayment2.dll";
static THINCA_V2_VERSION: &[u8] = b"2.2.0\0";

type GetVersionFn = unsafe extern "system" fn() -> u64;
type GetInstanceFn = unsafe extern "system" fn(u64) -> *mut ThincaMain;

static ORIG_GET_VERSION: AtomicUsize = AtomicUsize::new(0);
static ORIG_GET_INSTANCE: AtomicUsize = AtomicUsize::new(0);
static mut ORIG_GET_VERSION_PTR: *const () = ptr::null();
static mut ORIG_GET_INSTANCE_PTR: *const () = ptr::null();
static STUB: OnceLock<usize> = OnceLock::new();

#[repr(C, packed)]
struct ThincaImpl {
    unk0: usize,
    unk8: usize,
    initialize: usize,
    dispose: usize,
    set_resource: usize,
    set_payment_log: usize,
    set_client_log: usize,
    set_client_config: usize,
    unk40: usize,
    unk48: usize,
    set_client_certificate: usize,
    set_terminal_serial: usize,
    set_goods_code: usize,
    unk68: u64,
    set_event_interface: usize,
    gap78: [u64; 7],
    check_deal: usize,
    gap_b8: [u64; 41],
    cancel_request: usize,
    select_button: usize,
    gap210: [u64; 2],
    unk220: usize,
    unk228: usize,
}

#[repr(C, packed)]
struct ThincaMain {
    impl1: *mut ThincaImpl,
    rest: [usize; 97],
}

const _: () = assert!(std::mem::size_of::<ThincaImpl>() == 0x230);
const _: () = assert!(std::mem::size_of::<ThincaMain>() == 0x310);

#[applechu_macros::config_section(stage = Platform, order = 95)]
pub fn init(api: &Api, config: &EpayConfig) {
    register_values();
    preload_dependencies(api);
    if !config.hook {
        api.log_info("E-pay registry compatibility enabled");
        return;
    }

    let _ = STUB.set(create_stub() as usize);
    unsafe {
        let symbols = [
            HookSymbol {
                name: "ThincaPaymentGetVersion",
                patch: hooked_get_version as *const (),
                original: ptr::addr_of_mut!(ORIG_GET_VERSION_PTR),
            },
            HookSymbol {
                name: "__imp_ThincaPaymentGetInstance",
                patch: hooked_get_instance as *const (),
                original: ptr::addr_of_mut!(ORIG_GET_INSTANCE_PTR),
            },
            HookSymbol {
                name: "ThincaPaymentGetInstance",
                patch: hooked_get_instance as *const (),
                original: ptr::addr_of_mut!(ORIG_GET_INSTANCE_PTR),
            },
        ];
        proc_addr::push(THINCA_V1_DLL, &symbols, sync_originals);
        let v2_symbols = thinca2_hook_symbols();
        proc_addr::push(THINCA_V2_DLL, &v2_symbols, sync_noop);
        proc_addr::push_get_proc_ordinal_override(thinca_ordinal_override);
        let mut patched = hook_table_apply(null_module(), THINCA_V1_DLL, &symbols);
        patched += hook_table_apply(null_module(), THINCA_V2_DLL, &v2_symbols);
        let ordinal_symbols = [
            OrdinalHookSymbol {
                ordinal: 1,
                patch: hooked_get_version as *const (),
                original: ptr::addr_of_mut!(ORIG_GET_VERSION_PTR),
            },
            OrdinalHookSymbol {
                ordinal: 2,
                patch: hooked_get_instance as *const (),
                original: ptr::addr_of_mut!(ORIG_GET_INSTANCE_PTR),
            },
        ];
        patched += hook_table_apply_ordinals(null_module(), THINCA_V1_DLL, &ordinal_symbols);
        patched +=
            hook_table_apply_ordinals(null_module(), THINCA_V2_DLL, &thinca2_ordinal_symbols());
        sync_originals();
        api.log_info(&format!(
            "E-pay compatibility ready with {patched} patched entries"
        ));
    }
}

fn thinca_ordinal_override(module: usize, ordinal: u16) -> Option<*const ()> {
    let v1 = unsafe { GetModuleHandleA(c"ThincaPayment.dll".as_ptr().cast()) };
    if !v1.is_null() && v1 as usize == module {
        return match ordinal {
            1 => Some(hooked_get_version as *const ()),
            2 => Some(hooked_get_instance as *const ()),
            _ => None,
        };
    }

    let v2 = unsafe { GetModuleHandleA(c"thincapayment2.dll".as_ptr().cast()) };
    if !v2.is_null() && v2 as usize == module {
        return thinca2_ordinal_detour(ordinal);
    }

    None
}

fn thinca2_ordinal_detour(ordinal: u16) -> Option<*const ()> {
    match ordinal {
        1 => Some(thinca2_get_version as *const ()),
        2 => Some(thinca2_create_handle as *const ()),
        4 => Some(thinca2_is_running as *const ()),
        11 | 12 => Some(thinca2_get_brand_data as *const ()),
        3 | 5 | 6 | 9 | 10 | 14 | 18 | 20 | 24 | 26 | 41 | 45 | 47 | 48 | 52 => {
            Some(thinca2_ok as *const ())
        }
        _ => None,
    }
}

fn thinca2_ordinal_symbols() -> Vec<OrdinalHookSymbol> {
    const ORDINALS: &[u16] = &[
        1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 14, 18, 20, 24, 26, 41, 45, 47, 48, 52,
    ];
    ORDINALS
        .iter()
        .filter_map(|&ordinal| {
            thinca2_ordinal_detour(ordinal).map(|patch| OrdinalHookSymbol {
                ordinal,
                patch,
                original: ptr::null_mut(),
            })
        })
        .collect()
}

fn thinca2_hook_symbols() -> Vec<HookSymbol> {
    const EXPORTS: &[(&str, u16)] = &[
        ("ThincaPayment2_GetVersion", 1),
        ("ThincaPayment2_CreateHandle", 2),
        ("ThincaPayment2_CloseHandle", 3),
        ("ThincaPayment2_IsRunning", 4),
        ("ThincaPayment2_LoadBrandResource", 5),
        ("ThincaPayment2_LoadRwAdapter", 6),
        ("ThincaPayment2_SetGoodsCode", 9),
        ("ThincaPayment2_SetQrCodeImageFormat", 10),
        ("ThincaPayment2_GetBrandName", 11),
        ("ThincaPayment2_GetBrandIcon", 12),
        ("ThincaPayment2_AddEvent", 14),
        ("ThincaPayment2_AuthenticateTerminal", 18),
        ("ThincaPayment2_RemoveTerminal", 20),
        ("ThincaPayment2_CheckDeal", 24),
        ("ThincaPayment2_NfcPayment", 26),
        ("ThincaPayment2_NfcBalanceInquiry", 41),
        ("ThincaPayment2_QrMpmPayment", 45),
        ("ThincaPayment2_QrMpmVoidPayment", 47),
        ("ThincaPayment2_CancelRequest", 48),
        ("ThincaPayment2_CheckBrandListForEachService", 52),
    ];
    EXPORTS
        .iter()
        .filter_map(|&(name, ordinal)| {
            thinca2_ordinal_detour(ordinal).map(|patch| HookSymbol {
                name,
                patch,
                original: ptr::null_mut(),
            })
        })
        .collect()
}

fn sync_noop() {}

fn register_values() {
    reg_hook::push_key(
        HKEY_LOCAL_MACHINE,
        "SOFTWARE\\TFPaymentService\\ThincaRwAdapter",
        vec![RegValue::string(
            "TfpsAimeRwAdapter",
            "aime_rw_adapterMD.dll",
        )],
    );
    reg_hook::push_key(
        HKEY_LOCAL_MACHINE,
        "SOFTWARE\\TFPaymentService\\ThincaTcapClient",
        vec![
            RegValue::string("CaLocation", "ca.pem"),
            RegValue::string("ThincaTcapClientPath", "thincatcapclient.dll"),
            RegValue::dword("ClientNetworkTimeout", 20_000),
        ],
    );
    reg_hook::push_key(
        HKEY_LOCAL_MACHINE,
        "SOFTWARE\\TFPaymentService\\ThincaTcapClient\\URL0",
        vec![
            RegValue::string("Pattern", ".*\\.jsp"),
            RegValue::dword("ClientNetworkTimeout", 5_000),
        ],
    );
    reg_hook::push_key(
        HKEY_LOCAL_MACHINE,
        "SOFTWARE\\TFPaymentService\\ThincaTcapClient\\URL1",
        vec![
            RegValue::string("Pattern", ".*(closing|remove).*"),
            RegValue::dword("ClientNetworkTimeout", 60_000),
        ],
    );
}

fn preload_dependencies(api: &Api) {
    for (name, apply_dns) in [
        (b"thincahttpclient.dll\0".as_slice(), true),
        (b"thincatcapclient.dll\0".as_slice(), false),
    ] {
        let module = unsafe { LoadLibraryA(name.as_ptr()) };
        if module.is_null() {
            api.log_warn(&format!(
                "Failed to load E-pay dependency: {}",
                cstr_name(name)
            ));
            continue;
        }
        attach_dependency_hooks(api, cstr_name(name), module, apply_dns);
    }

    // 2.55 起支付库由 ThincaPayment.dll 升级为 thincapayment2.dll，按版本存在性二选一预加载
    let mut payment_loaded = false;
    for name in [
        b"thincapayment2.dll\0".as_slice(),
        b"ThincaPayment.dll\0".as_slice(),
    ] {
        let module = unsafe { LoadLibraryA(name.as_ptr()) };
        if !module.is_null() {
            attach_dependency_hooks(api, cstr_name(name), module, false);
            payment_loaded = true;
            break;
        }
    }
    if !payment_loaded {
        api.log_warn("Failed to load E-pay dependency: ThincaPayment.dll / thincapayment2.dll");
    }
}

fn cstr_name(name: &[u8]) -> String {
    String::from_utf8_lossy(&name[..name.len().saturating_sub(1)]).into_owned()
}

fn attach_dependency_hooks(api: &Api, name: String, module: HMODULE, apply_dns: bool) {
    let path_patched = unsafe { applechu::platform::path_hook::apply_hooks(module) };
    let dns_patched = if apply_dns {
        unsafe { crate::dns::apply_hooks(module) }
    } else {
        0
    };
    if path_patched + dns_patched > 0 {
        api.log_info(&format!("E-pay dependency attached: {name}"));
    }
}

fn create_stub() -> *mut ThincaMain {
    let implementation = Box::new(ThincaImpl {
        unk0: 0,
        unk8: thinca_unk8 as *const () as usize,
        initialize: thinca_initialize as *const () as usize,
        dispose: thinca_no_args as *const () as usize,
        set_resource: thinca_string as *const () as usize,
        set_payment_log: thinca_payment_log as *const () as usize,
        set_client_log: thinca_client_log as *const () as usize,
        set_client_config: thinca_client_config as *const () as usize,
        unk40: 0,
        unk48: 0,
        set_client_certificate: thinca_string_value as *const () as usize,
        set_terminal_serial: thinca_string as *const () as usize,
        set_goods_code: thinca_string as *const () as usize,
        unk68: 0,
        set_event_interface: thinca_pointer as *const () as usize,
        gap78: [0; 7],
        check_deal: thinca_pointer as *const () as usize,
        gap_b8: [0; 41],
        cancel_request: thinca_no_args as *const () as usize,
        select_button: thinca_no_args as *const () as usize,
        gap210: [0; 2],
        unk220: thinca_value as *const () as usize,
        unk228: thinca_value as *const () as usize,
    });
    Box::into_raw(Box::new(ThincaMain {
        impl1: Box::into_raw(implementation),
        rest: [0; 97],
    }))
}

fn sync_originals() {
    ORIG_GET_VERSION.store(unsafe { ORIG_GET_VERSION_PTR as usize }, Ordering::Release);
    ORIG_GET_INSTANCE.store(unsafe { ORIG_GET_INSTANCE_PTR as usize }, Ordering::Release);
}

unsafe extern "system" fn hooked_get_version() -> u64 {
    0x0104_0B00
}

unsafe extern "system" fn hooked_get_instance(_version: u64) -> *mut ThincaMain {
    STUB.get()
        .copied()
        .map_or(ptr::null_mut(), |stub| stub as *mut ThincaMain)
}

unsafe extern "system" fn thinca_unk8(_this: *mut ThincaImpl) {}
unsafe extern "system" fn thinca_initialize(_this: *mut ThincaImpl, _value: u64) -> u64 {
    0
}
unsafe extern "system" fn thinca_no_args(_this: *mut ThincaImpl) -> u64 {
    0
}
unsafe extern "system" fn thinca_string(_this: *mut ThincaImpl, _value: *mut c_char) -> u64 {
    0
}
unsafe extern "system" fn thinca_string_value(
    _this: *mut ThincaImpl,
    _value: *mut c_char,
    _number: u64,
) -> u64 {
    0
}
unsafe extern "system" fn thinca_payment_log(
    _this: *mut ThincaImpl,
    _value: u64,
    _log: *mut c_char,
    _value2: u64,
    _limit: *const c_char,
) -> u64 {
    0
}
unsafe extern "system" fn thinca_client_log(
    _this: *mut ThincaImpl,
    _value: u64,
    _log: *mut c_char,
) -> u64 {
    0
}
unsafe extern "system" fn thinca_client_config(
    _this: *mut ThincaImpl,
    _log: *mut c_char,
    _value: u64,
) -> u64 {
    0
}
unsafe extern "system" fn thinca_pointer(_this: *mut ThincaImpl, _value: *mut c_void) -> u64 {
    0
}
unsafe extern "system" fn thinca_value(_this: *mut ThincaImpl, _value: u64) -> u64 {
    0
}

unsafe extern "system" fn thinca2_get_version() -> *const c_char {
    THINCA_V2_VERSION.as_ptr().cast()
}

unsafe extern "system" fn thinca2_create_handle(
    _cfg: *const c_void,
    _a2: usize,
    _a3: usize,
    out_handle: *mut usize,
) -> i32 {
    if !out_handle.is_null() {
        *out_handle = 1;
    }
    0
}

unsafe extern "system" fn thinca2_is_running(_handle: usize) -> i32 {
    0
}

unsafe extern "system" fn thinca2_get_brand_data(
    _handle: usize,
    _brand: u32,
    buf: *mut u8,
    out_size: *mut u32,
) -> i32 {
    if !buf.is_null() {
        *buf = 0;
    }
    if !out_size.is_null() {
        *out_size = 0;
    }
    0
}

unsafe extern "system" fn thinca2_ok() -> i32 {
    0
}

#[allow(dead_code)]
unsafe fn original_version() -> Option<GetVersionFn> {
    let address = ORIG_GET_VERSION.load(Ordering::Acquire);
    (address != 0).then(|| std::mem::transmute(address))
}

#[allow(dead_code)]
unsafe fn original_instance() -> Option<GetInstanceFn> {
    let address = ORIG_GET_INSTANCE.load(Ordering::Acquire);
    (address != 0).then(|| std::mem::transmute(address))
}
