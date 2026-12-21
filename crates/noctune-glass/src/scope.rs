use std::cell::Cell;

thread_local! {
    static GLASS_DEPTH: Cell<usize> = const { Cell::new(0) };
    static NESTED_GLASS_PREVENTED_COUNT: Cell<u64> = const { Cell::new(0) };
}

/// RAII guard for an active Liquid Glass surface paint scope.
///
/// While this guard is alive on the current thread, [`GlassScope::is_active`]
/// returns `true` and any nested [`GlassScope::try_enter`] call will refuse to
/// allocate a second glass backdrop and increment
/// [`nested_glass_prevented_count`].
#[derive(Debug)]
pub struct GlassScopeGuard {
    _private: (),
}

impl Drop for GlassScopeGuard {
    fn drop(&mut self) {
        GLASS_DEPTH.with(|depth| {
            let current = depth.get();
            depth.set(current.saturating_sub(1));
        });
    }
}

/// Zero-glass-on-glass runtime guard.
///
/// Apple's Liquid Glass design system forbids stacking refractive glass
/// surfaces on top of other refractive glass surfaces. Entering `GlassScope`
/// before painting children guarantees nested `GlassSurface` or `GlassGroup`
/// elements fall back to crisp solid/translucent non-refractive styling.
pub struct GlassScope;

impl GlassScope {
    /// Returns `true` when painting inside an active Liquid Glass surface.
    #[inline]
    #[must_use]
    pub fn is_active() -> bool {
        GLASS_DEPTH.with(|depth| depth.get() > 0)
    }

    /// Returns the current nesting depth (`0` outside glass, `1` inside top-level glass).
    #[inline]
    #[must_use]
    pub fn depth() -> usize {
        GLASS_DEPTH.with(Cell::get)
    }

    /// Attempts to enter a top-level Liquid Glass paint scope.
    ///
    /// Returns `Some(GlassScopeGuard)` if no outer glass scope is active, or
    /// `None` if already inside a glass scope (recording the prevented nested
    /// glass attempt in [`nested_glass_prevented_count`]).
    #[must_use]
    pub fn try_enter() -> Option<GlassScopeGuard> {
        let allowed = GLASS_DEPTH.with(|depth| {
            if depth.get() == 0 {
                depth.set(1);
                true
            } else {
                false
            }
        });

        if allowed {
            Some(GlassScopeGuard { _private: () })
        } else {
            NESTED_GLASS_PREVENTED_COUNT.with(|count| {
                count.set(count.get().saturating_add(1));
            });
            None
        }
    }

    /// Executes `f` inside a glass scope check.
    ///
    /// The closure receives `true` if a new top-level glass scope was entered
    /// (and automatically popped when `f` completes), or `false` if an outer
    /// glass scope was already active (in which case the nested attempt is
    /// recorded).
    #[inline]
    pub fn with<R>(f: impl FnOnce(bool) -> R) -> R {
        let guard = Self::try_enter();
        f(guard.is_some())
    }
}

/// Returns the number of nested glass-on-glass surface attempts prevented on
/// the current UI thread.
#[inline]
#[must_use]
pub fn nested_glass_prevented_count() -> u64 {
    NESTED_GLASS_PREVENTED_COUNT.with(Cell::get)
}

/// Resets the nested glass-on-glass prevention counter on the current thread.
#[inline]
pub fn reset_nested_glass_prevented_count() {
    NESTED_GLASS_PREVENTED_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_allows_single_glass_and_prevents_nested_glass() {
        reset_nested_glass_prevented_count();
        assert!(!GlassScope::is_active());
        assert_eq!(GlassScope::depth(), 0);

        let outer = GlassScope::try_enter();
        assert!(outer.is_some());
        assert!(GlassScope::is_active());
        assert_eq!(GlassScope::depth(), 1);
        assert_eq!(nested_glass_prevented_count(), 0);

        let nested = GlassScope::try_enter();
        assert!(nested.is_none());
        assert_eq!(nested_glass_prevented_count(), 1);

        let nested_again = GlassScope::try_enter();
        assert!(nested_again.is_none());
        assert_eq!(nested_glass_prevented_count(), 2);

        drop(outer);
        assert!(!GlassScope::is_active());
        assert_eq!(GlassScope::depth(), 0);

        let fresh = GlassScope::try_enter();
        assert!(fresh.is_some());
        assert_eq!(nested_glass_prevented_count(), 2);
    }

    #[test]
    fn scope_with_cleans_up_automatically() {
        reset_nested_glass_prevented_count();

        let outer_res = GlassScope::with(|allowed| {
            assert!(allowed);
            GlassScope::with(|inner_allowed| {
                assert!(!inner_allowed);
                42
            })
        });

        assert_eq!(outer_res, 42);
        assert!(!GlassScope::is_active());
        assert_eq!(nested_glass_prevented_count(), 1);
    }
}
