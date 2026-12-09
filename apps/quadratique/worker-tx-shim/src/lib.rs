use std::cell::Cell;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TxShimError<E> {
    Inner(E),
    Nested,
    Runtime(String),
}

const ROLLBACK_SENTINEL: &str = "__quadratique_tx_rollback__";

thread_local! {
    static IN_TRANSACTION: Cell<bool> = const { Cell::new(false) };
}

struct ResetGuard;

impl Drop for ResetGuard {
    fn drop(&mut self) {
        IN_TRANSACTION.with(|active| active.set(false));
    }
}

pub fn transaction_sync_with<F, T, E, R>(runner: R, work: F) -> Result<T, TxShimError<E>>
where
    F: FnOnce() -> Result<T, E>,
    R: FnOnce(&mut dyn FnMut() -> Result<(), &'static str>) -> Result<(), String>,
{
    if IN_TRANSACTION.with(|active| active.replace(true)) {
        return Err(TxShimError::Nested);
    }
    let _reset = ResetGuard;

    let mut work = Some(work);
    let mut outcome = None;
    let mut invoke = || -> Result<(), &'static str> {
        let res = work.take().expect("transaction callback invoked twice")();
        let failed = res.is_err();
        outcome = Some(res);
        if failed {
            Err(ROLLBACK_SENTINEL)
        } else {
            Ok(())
        }
    };

    let runner_res = runner(&mut invoke);
    match (outcome, runner_res) {
        (Some(Err(err)), _) => Err(TxShimError::Inner(err)),
        (Some(Ok(val)), Ok(())) => Ok(val),
        (_, Err(msg)) => Err(TxShimError::Runtime(msg)),
        (None, Ok(())) => Err(TxShimError::Runtime(
            "transactionSync finished without running callback".into(),
        )),
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::ScopedClosure;
    use wasm_bindgen::prelude::*;

    use super::{TxShimError, transaction_sync_with};

    #[wasm_bindgen]
    extern "C" {
        type DurableObjectStorageSync;

        #[wasm_bindgen(method, catch, js_name = transactionSync)]
        fn transaction_sync_js(
            this: &DurableObjectStorageSync,
            cb: &js_sys::Function,
        ) -> Result<JsValue, JsValue>;
    }

    pub fn transaction_sync<F, T, E>(
        storage: &worker_sys::types::DurableObjectStorage,
        work: F,
    ) -> Result<T, TxShimError<E>>
    where
        F: FnOnce() -> Result<T, E>,
    {
        transaction_sync_with(
            |invoke| {
                let mut cb = || -> Result<JsValue, JsValue> {
                    invoke()
                        .map(|()| JsValue::UNDEFINED)
                        .map_err(JsValue::from_str)
                };
                let closure =
                    ScopedClosure::<dyn FnMut() -> Result<JsValue, JsValue>>::borrow_mut_assert_unwind_safe(
                        &mut cb,
                    );
                let res = storage
                    .unchecked_ref::<DurableObjectStorageSync>()
                    .transaction_sync_js(closure.as_js_value().unchecked_ref());
                drop(closure);
                res.map(|_| ())
                    .map_err(|err| err.as_string().unwrap_or_else(|| format!("{err:?}")))
            },
            work,
        )
    }
}

#[cfg(target_arch = "wasm32")]
pub use wasm::transaction_sync;

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{TxShimError, transaction_sync_with};

    type TestCallback<'a> = &'a mut dyn FnMut() -> Result<(), &'static str>;

    fn fake_tx<'a>(
        committed: &'a Cell<bool>,
        rolled_back: &'a Cell<bool>,
    ) -> impl FnOnce(TestCallback<'_>) -> Result<(), String> + 'a {
        move |cb| match cb() {
            Ok(()) => {
                committed.set(true);
                Ok(())
            }
            Err(err) => {
                rolled_back.set(true);
                Err(err.to_owned())
            }
        }
    }

    #[test]
    fn commits_and_returns_value() {
        let committed = Cell::new(false);
        let rolled_back = Cell::new(false);
        let val = transaction_sync_with(fake_tx(&committed, &rolled_back), || Ok::<_, &str>(42))
            .expect("commits");
        assert_eq!(val, 42);
        assert!(committed.get());
        assert!(!rolled_back.get());
    }

    #[test]
    fn rolls_back_and_recovers_typed_error() {
        let committed = Cell::new(false);
        let rolled_back = Cell::new(false);
        let err = transaction_sync_with(fake_tx(&committed, &rolled_back), || Err::<(), _>("boom"))
            .expect_err("rolls back");
        assert_eq!(err, TxShimError::Inner("boom"));
        assert!(!committed.get());
        assert!(rolled_back.get());
    }

    #[test]
    fn rejects_nested_transaction_without_corrupting_outer_slot() {
        let committed = Cell::new(false);
        let rolled_back = Cell::new(false);
        let nested_res = transaction_sync_with(fake_tx(&committed, &rolled_back), || {
            let inner = transaction_sync_with(
                |_| panic!("outer slot guard should fail before calling inner runner"),
                || Ok::<_, &str>(()),
            );
            assert_eq!(inner, Err(TxShimError::Nested));
            Ok::<_, &str>("outer-ok")
        });
        assert_eq!(nested_res, Ok("outer-ok"));
        assert!(committed.get());
    }

    #[test]
    fn resets_slot_on_panic_so_later_transactions_succeed() {
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = transaction_sync_with(
                |cb| cb().map_err(str::to_owned),
                || -> Result<(), &str> { panic!("simulated panic") },
            );
        }));
        assert!(panicked.is_err());

        let committed = Cell::new(false);
        let rolled_back = Cell::new(false);
        let after = transaction_sync_with(fake_tx(&committed, &rolled_back), || Ok::<_, &str>(7));
        assert_eq!(after, Ok(7));
        assert!(committed.get());
    }
}
