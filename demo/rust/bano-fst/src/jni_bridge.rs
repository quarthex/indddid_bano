//! Pont JNI : expose `Index` à Java pour l'app Android.
//!
//! Compilé UNIQUEMENT avec la feature `jni` (voir Cargo.toml) afin de ne pas
//! alourdir le binaire CLI desktop. Côté Java, la classe
//! `com.example.bano.BanoFst` déclare 3 méthodes `native` dont les noms se
//! mappent EXACTEMENT sur les fonctions ci-dessous (convention JNI :
//! `Java_<package_avec_underscores>_<Classe>_<methode>`).
//!
//! Le `handle` (jlong) renvoyé par `nativeOpen` est un pointeur brut vers un
//! `Box<Index>` ; Java le garde et le repasse à `nativeSearch`/`nativeClose`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use jni::objects::{JClass, JString};
use jni::sys::{jint, jlong, jstring};
use jni::JNIEnv;

use crate::index::{hits_to_json, Index};

static INDEXES: LazyLock<Mutex<HashMap<jlong, Arc<Index>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

enum Error {
    /// Unable to decode a string
    BadString,
    /// Invalid handle (not in INDEXES)
    BadHandle,
    /// Unable to lock the mutex
    Lock,
    /// Unable to open the index
    Open,
}

/// Try to open an index
fn native_open(mut env: JNIEnv, dir: JString) -> Result<jlong, Error> {
    static HANDLE: AtomicI64 = AtomicI64::new(1);

    // Try to convert the Java argument into Rust.
    let dir: String = env
        .get_string(&dir)
        .inspect_err(|err| eprintln!("Unable to decode the argument: {err}"))
        .map_err(|_| Error::BadString)?
        .into();

    // Try to open the index.
    let index = Index::open(&dir)
        .inspect_err(|err| eprintln!("Unable to open the index: {err}"))
        .map_err(|_| Error::Open)?;

    // Insert it into the global collection.
    let mut map = INDEXES
        .lock()
        .inspect_err(|err| eprintln!("Unable to lock the mutex: {err}"))
        .map_err(|_| Error::Lock)?;

    let handle = HANDLE.fetch_add(1, Ordering::Relaxed);
    map.insert(handle, Arc::new(index));

    // Its handle is its position in the vector.
    Ok(handle)
}

/// Ouvre l'index (dossier passé en String). Renvoie un handle (>0) ou 0 si échec.
#[no_mangle]
pub extern "system" fn Java_com_example_bano_BanoFst_nativeOpen(
    env: JNIEnv,
    _class: JClass,
    dir: JString,
) -> jlong {
    native_open(env, dir).unwrap_or(0)
}

/// Try to query an opened index.
fn native_search(
    mut env: JNIEnv,
    handle: jlong,
    query: JString,
    limit: jint,
) -> Result<jstring, Error> {
    // Convert the query from a Java into a Rust type.
    let query: String = env.get_string(&query).map_err(|_| Error::BadString)?.into();

    // Select the index by handle.
    let index = INDEXES
        // Exclusive access to the global lock.
        .lock()
        .inspect_err(|err| eprintln!("Unable to lock the mutex: {err}"))
        .map_err(|_| Error::Lock)?
        // Find by handle
        .get(&handle)
        .ok_or(Error::BadHandle)
        .inspect_err(|_| eprintln!("Handle {handle} not found (Already freed?)"))?
        .clone();

    // Query the index.
    let limit = limit.max(0).cast_unsigned() as usize;
    let hits = index.search(&query, limit).unwrap_or_default();

    // Convert to JSON.
    let json = hits_to_json(&hits);

    // Convert to Java.
    let json = env
        .new_string(json)
        .map_err(|_| Error::BadString)?
        .into_raw();

    Ok(json)
}

/// Recherche. Renvoie une chaîne JSON `[{score,voie,cp,ville}, ...]`.
#[no_mangle]
pub extern "system" fn Java_com_example_bano_BanoFst_nativeSearch(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    query: JString,
    limit: jint,
) -> jstring {
    native_search(env, handle, query, limit).unwrap_or_default()
}

/// Libère l'index (reprend la propriété du Box et le drop).
#[no_mangle]
pub extern "system" fn Java_com_example_bano_BanoFst_nativeClose(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    match INDEXES.lock() {
        Ok(mut map) => {
            if let Some(index) = map.remove(&handle) {
                drop(index)
            }
        }
        Err(err) => eprintln!("Unable to lock the mutex: {err}"),
    }
}
