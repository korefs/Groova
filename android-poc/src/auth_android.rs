//! JNI bridge to `GroovaActivity`'s in-memory YouTube authorization flow.
//!
//! Integration requires `jni = "0.21"` as an Android-only dependency, plus the
//! existing `winit` Android activity feature. Declare this module under
//! `#[cfg(target_os = "android")]` and pass the `AndroidApp` received by
//! `android_main` to these functions. Request authorization only after an
//! explicit user action; poll for the result without blocking the UI.
//!
//! `take_youtube_authorization_result` consumes the Java result: `None` means
//! no result is ready, and `Some` contains either `ok:TOKEN` or `error:CODE`.
//! Treat the entire returned string as secret: never log it or expose it in an
//! error message. The caller is responsible for handling and retaining tokens.

use jni::objects::{JObject, JString};
use jni::{JNIEnv, JavaVM};
use winit::platform::android::activity::AndroidApp;

/// An opaque bridge failure. Java exception details may contain secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthBridgeError;

/// Starts authorization. `false` means a request or unconsumed result exists.
pub fn request_youtube_authorization(app: &AndroidApp) -> Result<bool, AuthBridgeError> {
    with_activity(app, |env, activity| {
        env.call_method(activity, "requestYoutubeAuthorization", "()Z", &[])?
            .z()
    })
}

/// Consumes the result, if present. The returned string may contain a token.
pub fn take_youtube_authorization_result(
    app: &AndroidApp,
) -> Result<Option<String>, AuthBridgeError> {
    with_activity(app, |env, activity| {
        let result = env
            .call_method(
                activity,
                "takeYoutubeAuthorizationResult",
                "()Ljava/lang/String;",
                &[],
            )?
            .l()?;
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
) -> Result<T, AuthBridgeError> {
    // SAFETY: AndroidApp supplies the process JavaVM pointer, valid while app is alive.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|_| AuthBridgeError)?;
    let mut env = vm.attach_current_thread().map_err(|_| AuthBridgeError)?;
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
    result.map_err(|_| AuthBridgeError)
}
