//! serde_json turns NaN and infinities into null before the formatter sees them.
//! A round trip cannot detect that loss for `Option<f32>` or `Option<f64>`. Check
//! floats at the Serde boundary, forwarding all other values in the same pass.
use serde::ser::{self, Error, Serialize, Serializer};

pub(super) struct Finite<T>(pub T);

impl<T: Serialize> Serialize for Finite<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(Finite(serializer))
    }
}

macro_rules! forward {
    ($($method:ident($($arg:ident: $ty:ty),*);)*) => {$(
        fn $method(self, $($arg: $ty),*) -> Result<S::Ok, S::Error> {
            self.0.$method($($arg),*)
        }
    )*};
}

macro_rules! containers {
    ($($kind:ident => $method:ident($($arg:ident: $ty:ty),*);)*) => {$(
        type $kind = Finite<S::$kind>;
        fn $method(self, $($arg: $ty),*) -> Result<Self::$kind, S::Error> {
            self.0.$method($($arg),*).map(Finite)
        }
    )*};
}

impl<S: Serializer> Serializer for Finite<S> {
    type Ok = S::Ok;
    type Error = S::Error;

    fn serialize_f32(self, v: f32) -> Result<S::Ok, S::Error> {
        if !v.is_finite() {
            return Err(S::Error::custom("non-finite f32"));
        }
        self.0.serialize_f32(v)
    }

    fn serialize_f64(self, v: f64) -> Result<S::Ok, S::Error> {
        if !v.is_finite() {
            return Err(S::Error::custom("non-finite f64"));
        }
        self.0.serialize_f64(v)
    }

    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<S::Ok, S::Error> {
        self.0.serialize_some(&Finite(value))
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<S::Ok, S::Error> {
        self.0.serialize_newtype_struct(name, &Finite(value))
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<S::Ok, S::Error> {
        self.0
            .serialize_newtype_variant(name, index, variant, &Finite(value))
    }

    fn is_human_readable(&self) -> bool {
        self.0.is_human_readable()
    }

    fn collect_str<T: ?Sized + std::fmt::Display>(self, value: &T) -> Result<S::Ok, S::Error> {
        self.0.collect_str(value)
    }

    forward! {
        serialize_bool(v: bool);
        serialize_i8(v: i8);
        serialize_i16(v: i16);
        serialize_i32(v: i32);
        serialize_i64(v: i64);
        serialize_i128(v: i128);
        serialize_u8(v: u8);
        serialize_u16(v: u16);
        serialize_u32(v: u32);
        serialize_u64(v: u64);
        serialize_u128(v: u128);
        serialize_char(v: char);
        serialize_str(v: &str);
        serialize_bytes(v: &[u8]);
        serialize_none();
        serialize_unit();
        serialize_unit_struct(name: &'static str);
        serialize_unit_variant(name: &'static str, index: u32, variant: &'static str);
    }
    containers! {
        SerializeSeq => serialize_seq(len: Option<usize>);
        SerializeTuple => serialize_tuple(len: usize);
        SerializeTupleStruct => serialize_tuple_struct(name: &'static str, len: usize);
        SerializeTupleVariant => serialize_tuple_variant(name: &'static str, index: u32, variant: &'static str, len: usize);
        SerializeMap => serialize_map(len: Option<usize>);
        SerializeStruct => serialize_struct(name: &'static str, len: usize);
        SerializeStructVariant => serialize_struct_variant(name: &'static str, index: u32, variant: &'static str, len: usize);
    }
}

// Re-enter the check for each nested value, including map keys.
macro_rules! fields {
    ($kind:ident, $($method:ident $(($key:ident))?),+) => {
        impl<C: ser::$kind> ser::$kind for Finite<C> {
            type Ok = C::Ok;
            type Error = C::Error;
            $(
                fn $method<T: ?Sized + Serialize>(&mut self, $($key: &'static str,)? value: &T) -> Result<(), C::Error> {
                    self.0.$method($($key,)? &Finite(value))
                }
            )+
            fn end(self) -> Result<C::Ok, C::Error> {
                self.0.end()
            }
        }
    };
}
fields!(SerializeSeq, serialize_element);
fields!(SerializeTuple, serialize_element);
fields!(SerializeTupleStruct, serialize_field);
fields!(SerializeTupleVariant, serialize_field);
fields!(SerializeMap, serialize_key, serialize_value);
fields!(SerializeStruct, serialize_field(key));
fields!(SerializeStructVariant, serialize_field(key));
