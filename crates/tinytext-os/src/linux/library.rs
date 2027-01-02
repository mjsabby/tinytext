//! Finds the libraries of the system while the program runs.
//!
//! So it starts without them, and says what is missing when a backend is made. Nothing has to be there to build it either.

use crate::Error;
use core::ffi::c_void;
use core::ptr::NonNull;
use libloading::Library;

/// Opens a library.
pub fn open(file: &'static str) -> Result<Library, Error> {
    // SAFETY: These are the libraries that most programs with a window load when they start, and they may be loaded at any time.
    unsafe { Library::new(file) }.map_err(|why| because("a library of the system is missing", file, &why))
}

/// Finds a function.
///
/// # Safety
///
/// `F` has to be a pointer to a function, and one of the kind that this is. It must not be called once the library is closed.
pub unsafe fn find<F: Copy>(library: &Library, name: &str) -> Result<F, Error> {
    // SAFETY: The caller has promised it.
    let found = unsafe { library.get::<F>(name) };
    found.map(|function| *function).map_err(|why| because("a library of the system is too old", name, &why))
}

/// What the system says is not in the error itself, but in the one behind it.
fn because(what: &'static str, name: &str, why: &libloading::Error) -> Error {
    match core::error::Error::source(why) {
        Some(why) => Error::because(what, format_args!("{name} ({why})")),
        None => Error::because(what, name),
    }
}

/// Something of a library that is let go of in the end.
pub struct Owned {
    it: NonNull<c_void>,
    destroy: unsafe extern "C" fn(*mut c_void),
}

impl Owned {
    /// # Safety
    ///
    /// `destroy` has to be what lets go of `it`, and nobody else may do so.
    pub unsafe fn new(it: *mut c_void, destroy: unsafe extern "C" fn(*mut c_void)) -> Result<Self, Error> {
        NonNull::new(it).map(|it| Self { it, destroy }).ok_or(Error::new("a library of the system is out of memory"))
    }

    pub fn as_ptr(&self) -> *mut c_void {
        self.it.as_ptr()
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: Whoever made this has promised that it is right.
        unsafe { (self.destroy)(self.it.as_ptr()) };
    }
}

/// Functions of a library, as a struct with a pointer to each. It is opened once, and never closed: GLib does not take well to that.
macro_rules! library {
    ($name:ident, $file:literal, { $(fn $function:ident($($arguments:tt)*) $(-> $result:ty)?;)* }) => {
        #[allow(non_snake_case, reason = "these are the names that they have in C")]
        struct $name {
            $($function: unsafe extern "C" fn($($arguments)*) $(-> $result)?,)*
            _library: libloading::Library,
        }

        impl $name {
            fn get() -> Result<&'static Self, Error> {
                static FOUND: std::sync::OnceLock<Result<$name, Error>> = std::sync::OnceLock::new();
                let load = || {
                    let library = crate::linux::library::open($file)?;
                    Ok(Self {
                        $(
                            // SAFETY: It is declared as it is in the headers of the library, which is never closed.
                            $function: unsafe { crate::linux::library::find(&library, stringify!($function)) }?,
                        )*
                        _library: library,
                    })
                };
                FOUND.get_or_init(load).as_ref().map_err(Error::clone)
            }
        }
    };
}
pub(super) use library;
