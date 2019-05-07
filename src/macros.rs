/// An item-position polyfill for std's `cfg_select!` on Rust 1.85.
///
/// MSRV(1.95): Remove this.
macro_rules! cfg_select {
    () => {
        compile_error! { "no cfg_select! arm matched" }
    };

    // Accept an optional comma after a braced item arm.
    (, $($rest:tt)*) => {
        cfg_select! { $($rest)* }
    };

    (_ => { $($body:tt)* } $(,)?) => { $($body)* };
    ($pred:meta => { $($body:tt)* } $($rest:tt)*) => {
        #[cfg($pred)]
        cfg_select! { _ => { $($body)* } }

        #[cfg(not($pred))]
        cfg_select! { $($rest)* }
    };
}

/// An expression-position polyfill for std's `cfg_select!` on Rust 1.85.
///
/// MSRV(1.95): Remove this.
macro_rules! cfg_select_expr {
    () => {
        compile_error! { "no cfg_select_expr! arm matched" }
    };

    (_ => $value:expr $(,)?) => { $value };
    ($pred:meta => $value:expr, $($rest:tt)*) => {
        match () {
            #[cfg($pred)]
            () => $value,
            #[cfg(not($pred))]
            () => cfg_select_expr! { $($rest)* },
        }
    };
    ($pred:meta => $value:expr) => {
        cfg_select_expr! { $pred => $value, }
    };
}
