//! JNI calls from the native UI to the platform player and text input.
use jni::objects::{JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use winit::platform::android::activity::AndroidApp;

#[unsafe(no_mangle)]
pub extern "system" fn Java_cc_groova_android_poc_GroovaActivity_control(
    mut env: JNIEnv<'_>, _: JClass<'_>, action: JString<'_>, value: i64,
) {
    if let Ok(name) = env.get_string(&action) {
        crate::player::control(&String::from(name), value);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_cc_groova_android_poc_GroovaActivity_cancelImport(_: JNIEnv<'_>, _: JClass<'_>) {
    crate::library::cancel_import();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_cc_groova_android_poc_GroovaSource_readRange(
    mut env: JNIEnv<'_>, _: JClass<'_>, url: JString<'_>, start: i64, size: i32,
) -> jni::sys::jbyteArray {
    let mut read = || {
        let url: String = env.get_string(&url).ok()?.into();
        let bytes = crate::resolve::read_range(&url, start.try_into().ok()?, size.try_into().ok()?).ok()?;
        Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
    };
    read().unwrap_or(std::ptr::null_mut())
}

pub fn command(app: &AndroidApp, action: &str, value: &str, extra: &str) -> Result<Option<String>, ()> {
    with_activity(app, |env, activity| {
        let action = env.new_string(action)?;
        let value = env.new_string(value)?;
        let extra = env.new_string(extra)?;
        let result = env.call_method(activity, "command",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&action), JValue::Object(&value), JValue::Object(&extra)])?.l()?;
        if result.is_null() {
            return Ok(None);
        }
        let value = JString::from(result);
        Ok(Some(env.get_string(&value)?.into()))
    })
}

fn with_activity<T>(
    app: &AndroidApp,
    call: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> jni::errors::Result<T>,
) -> Result<T, ()> {
    // SAFETY: AndroidApp supplies the process JavaVM pointer, valid while app is alive.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|_| ())?;
    let mut env = vm.attach_current_thread().map_err(|_| ())?;
    let result = env.with_local_frame(16, |env| {
        let raw_activity = app.activity_as_ptr();
        if raw_activity.is_null() {
            return Err(jni::errors::Error::NullPtr("activity"));
        }
        // SAFETY: AndroidApp owns a valid global Activity reference for its lifetime.
        // NewLocalRef creates a separate local reference, owned by this JNI frame;
        // never wrap or delete AndroidApp's original global reference.
        let local = unsafe {
            let raw_env = env.get_native_interface();
            let new_local_ref = (**raw_env)
                .NewLocalRef
                .ok_or(jni::errors::Error::NullPtr("NewLocalRef"))?;
            new_local_ref(raw_env, raw_activity.cast())
        };
        if local.is_null() {
            return Err(jni::errors::Error::NullPtr("activity local reference"));
        }
        // SAFETY: local is the fresh local reference created above, in this frame.
        let activity = unsafe { JObject::from_raw(local) };
        call(env, &activity)
    });
    if result.is_err() {
        // Do not describe the exception: it may include sensitive values. Clear it
        // before returning to a thread that may remain attached to the JVM.
        let _ = env.exception_clear();
    }
    result.map_err(|_| ())
}
