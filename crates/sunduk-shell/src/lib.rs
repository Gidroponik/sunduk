//! The Sunduk submenu in the right-click menu of Explorer.
//!
//! Explorer loads this library into its own process. So it only builds the menu and starts the
//! program, and nothing that goes wrong here may get out: every entry point catches panics.

mod extension;
mod items;
mod start;

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, E_UNEXPECTED, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

/// The program writes the same number to the registry.
pub const CLASS_ID: GUID = GUID::from_u128(0x8619E2CA_8EB1_4B52_ADBE_2F5BEE6EE613);

/// Objects that Explorer still holds. The library can be unloaded without them.
static OBJECTS: AtomicU32 = AtomicU32::new(0);

struct Alive;

impl Alive {
    fn new() -> Self {
        OBJECTS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Turns a panic into an error code.
fn guard<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(E_UNEXPECTED.into()))
}

#[implement(IClassFactory)]
struct Factory(#[allow(dead_code)] Alive);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        guard(|| {
            if !outer.is_null() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let menu: IUnknown = extension::Extension::new().into();
            // SAFETY: Explorer passes a place for the pointer.
            unsafe { menu.query(interface, object).ok() }
        })
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            OBJECTS.fetch_add(1, Ordering::AcqRel);
        } else {
            OBJECTS.fetch_sub(1, Ordering::AcqRel);
        }
        Ok(())
    }
}

/// # Safety
/// Called by COM with valid pointers.
#[unsafe(no_mangle)]
unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || interface.is_null() || object.is_null() {
        return E_POINTER;
    }
    let result = guard(|| {
        // SAFETY: checked above, and COM keeps them valid during the call.
        unsafe {
            *object = std::ptr::null_mut();
            if *class != CLASS_ID {
                return Err(CLASS_E_CLASSNOTAVAILABLE.into());
            }
            let factory: IUnknown = Factory(Alive::new()).into();
            factory.query(interface, object).ok()
        }
    });
    result.into()
}

#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::Acquire) == 0 { S_OK } else { S_FALSE }
}
