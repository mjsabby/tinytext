//! Calls `TinyTextOs`, from whatever thread it may be.

use crate::{Error, FontBlobs};
use core::slice;
use jni::objects::{JByteBuffer, JClassLoader, JIntArray, JObject};
use jni::refs::{Global, LoaderContext};
use jni::{Env, JavaVM, jni_sig, jni_str};
use tinytext_glyph::FontFace;

/// A `TinyTextOs`. What belongs to a thread, such as an [`Env`], is asked for each time and never kept.
pub struct Helper {
    vm: JavaVM,
    it: Global<JObject<'static>>,
}

impl Helper {
    /// `context` is any `android.content.Context` of the app. It knows where the classes of the app are, which a thread of Rust does not.
    pub fn new(env: &Env<'_>, context: &JObject<'_>, fonts: &FontBlobs<'_>) -> Result<Self, Error> {
        let why = |why: jni::errors::Error| Error::because("TinyTextOs can not be made", why);
        let vm = env.get_java_vm().map_err(why)?;
        // Whatever is thrown in here is caught, and is the error.
        let it = vm.attach_current_thread(|env| {
            let loader = env
                .call_method(context, jni_str!("getClassLoader"), jni_sig!("()Ljava/lang/ClassLoader;"), &[])?
                .l()?;
            let loader = env.cast_local::<JClassLoader<'_>>(loader)?;
            let name = jni_str!("io.github.mjsabby.tinytext.TinyTextOs");
            let class = LoaderContext::Loader(&loader).load_class(env, name, true)?;
            let inter = env.byte_array_from_slice(fonts.inter)?;
            let tnum = env.byte_array_from_slice(fonts.inter_tnum)?;
            let mono = env.byte_array_from_slice(fonts.jetbrains_mono)?;
            let it =
                env.new_object(&class, jni_sig!("([B[B[B)V"), &[(&inter).into(), (&tnum).into(), (&mono).into()])?;
            env.new_global_ref(it)
        });
        Ok(Self { vm, it: it.map_err(why)? })
    }

    /// Draws a letter, and copies its pixels. Gives how many columns and rows there are, how many of them are left of the pen and above the baseline,
    /// and how many bytes it is from one row to the next. Nothing if that can not be done.
    pub fn draw(
        &mut self,
        face: FontFace,
        text: &str,
        size_px: u16,
        shift: f32,
        pixels: &mut Vec<u8>,
    ) -> Option<[u16; 5]> {
        let drawn = self.vm.attach_current_thread(|env| -> jni::errors::Result<_> {
            let text = env.new_string(text)?;
            let about = [(face as i32).into(), (&text).into(), i32::from(size_px).into(), shift.into()];
            let drawn =
                env.call_method(&self.it, jni_str!("draw"), jni_sig!("(ILjava/lang/String;IF)[I"), &about)?.l()?;
            if drawn.is_null() {
                return Ok(None);
            }
            let mut numbers = [0; 5];
            env.cast_local::<JIntArray<'_>>(drawn)?.get_region(env, 0, &mut numbers)?;

            let sig = jni_sig!("()Ljava/nio/ByteBuffer;");
            let buffer = env.call_method(&self.it, jni_str!("getPixels"), sig, &[])?.l()?;
            let buffer = env.cast_local::<JByteBuffer<'_>>(buffer)?;
            let (first, size) = (env.get_direct_buffer_address(&buffer)?, env.get_direct_buffer_capacity(&buffer)?);
            let [_, h, .., stride] = numbers.map(|number| usize::try_from(number).unwrap_or(0));
            // SAFETY: The buffer has `size` bytes, which stay where they are for as long as `buffer` is there. Only `draw` writes to them, and that takes
            // `&mut self`.
            let all = unsafe { slice::from_raw_parts(first, size) };
            pixels.clear();
            pixels.extend_from_slice(all.get(..h.saturating_mul(stride)).unwrap_or_default());
            Ok(Some(numbers))
        });
        let [w, h, right, down, stride] = drawn.ok()??.map(|number| u16::try_from(number).ok());
        Some([w?, h?, right?, down?, stride?])
    }
}
