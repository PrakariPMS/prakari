macro_rules! closed_enum {
    (@unit $_:ident) => {
        ()
    };

    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $(
                $(#[$vmeta:meta])*
                $variant:ident => $value:expr
            ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis enum $name {
            $(
                $(#[$vmeta])*
                $variant,
            )+
        }

        impl $name {
            $vis const ALL: [Self; [$(closed_enum!(@unit $variant)),+].len()] = [
                $(Self::$variant,)+
            ];

            $vis const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $value,)+
                }
            }

            $vis fn parse(text: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|item| item.as_str() == text)
            }
        }
    };

    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident: sql_list {
            $(
                $(#[$vmeta:meta])*
                $variant:ident => $value:expr
            ),+ $(,)?
        }
    ) => {
        closed_enum! {
            $(#[$meta])*
            $vis enum $name {
                $(
                    $(#[$vmeta])*
                    $variant => $value,
                )+
            }
        }

        impl $name {
            $vis fn sql_list(predicate: fn(Self) -> bool) -> ::alloc::string::String {
                crate::sql_names::sql_names(&Self::ALL, predicate, Self::as_str)
            }
        }
    };

    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident: error {
            $(
                $(#[$vmeta:meta])*
                $variant:ident => $message:expr
            ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis enum $name {
            $(
                $(#[$vmeta])*
                $variant,
            )+
        }

        impl ::core::fmt::Display for $name {
            fn fmt(&self, formatter: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                formatter.write_str(match self {
                    $(Self::$variant => $message,)+
                })
            }
        }

        impl ::core::error::Error for $name {}
    };

    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident: as_str, error {
            $(
                $(#[$vmeta:meta])*
                $variant:ident => $message:expr
            ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis enum $name {
            $(
                $(#[$vmeta])*
                $variant,
            )+
        }

        impl $name {
            $vis const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $message,)+
                }
            }
        }

        impl ::core::fmt::Display for $name {
            fn fmt(&self, formatter: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                formatter.write_str(self.as_str())
            }
        }

        impl ::core::error::Error for $name {}
    };

    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $(
                $(#[$vmeta:meta])*
                $variant:ident
            ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis enum $name {
            $(
                $(#[$vmeta])*
                $variant,
            )+
        }

        impl $name {
            $vis const ALL: [Self; [$(closed_enum!(@unit $variant)),+].len()] = [
                $(Self::$variant,)+
            ];
        }
    };
}
