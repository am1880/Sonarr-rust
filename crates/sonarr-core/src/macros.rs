/// Declares a fieldless enum with explicit `i32` discriminants plus
/// `as_i32` / `from_i32` helpers, for enums upstream stores as integers in
/// database columns.
macro_rules! int_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident = $value:expr ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[repr(i32)]
        $vis enum $name {
            $( $(#[$vmeta])* $variant = $value ),+
        }

        impl $name {
            /// The integer value upstream stores in database columns.
            pub fn as_i32(self) -> i32 {
                self as i32
            }

            /// Inverse of `as_i32`; `None` for an unknown value.
            pub fn from_i32(value: i32) -> Option<Self> {
                match value {
                    $( v if v == $value => Some(Self::$variant), )+
                    _ => None,
                }
            }
        }
    };
}
