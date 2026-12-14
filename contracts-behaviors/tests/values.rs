// SPDX-License-Identifier: BUSL-1.1
//! Each Rust type a field's type maps to writes values that match the field, and reads back what
//! it wrote; bytes that do not match read as nothing.

use contracts::check::{Field, FieldType};
use contracts_behaviors::typed::Value;

fn round_trip<V: Value + Clone + PartialEq + std::fmt::Debug>(value: V, field: Field) {
    let bytes = value.clone().encode();
    assert!(field.matches(&bytes), "{value:?} as {field:?}");
    assert_eq!(V::decode(&bytes), Some(value));
}

#[test]
fn values_round_trip_and_match_their_fields() {
    let field = |ty, size| Field { ty, size };
    round_trip(vec![0u8, 255], field(FieldType::Bytes, 2));
    round_trip(Vec::<u8>::new(), field(FieldType::Bytes, 2));
    round_trip("a\u{20ac}".to_owned(), field(FieldType::Text, 4));
    round_trip(String::new(), field(FieldType::Text, 1));
    round_trip(u64::MAX - 1, field(FieldType::U64, 8));
    round_trip(true, field(FieldType::Bool, 1));
    round_trip(false, field(FieldType::Bool, 1));
    round_trip([7u8; 64], field(FieldType::Exact, 64));
    round_trip(Box::new([7u8; 65]), field(FieldType::Exact, 65));
}

#[test]
fn bytes_that_do_not_match_read_as_nothing() {
    assert_eq!(String::decode(&[0xff]), None);
    assert_eq!(u64::decode(&[0; 7]), None);
    assert_eq!(bool::decode(&[2]), None);
    assert_eq!(bool::decode(&[]), None);
    assert_eq!(<[u8; 4]>::decode(&[0; 5]), None);
    assert_eq!(<Box<[u8; 65]>>::decode(&[0; 64]), None);
}
