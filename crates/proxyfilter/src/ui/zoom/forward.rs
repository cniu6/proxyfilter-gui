//! One-line forwarding: the method's own signature, answered by the wrapped
//! object in `self.0`.

macro_rules! forward {
    ($($(#[$meta:meta])* fn $name:ident(&$this:ident $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)?;)*) => {$(
        $(#[$meta])*
        fn $name(&$this $(, $arg: $ty)*) $(-> $ret)? {
            $this.0.$name($($arg),*)
        }
    )*};
}

pub(super) use forward;
