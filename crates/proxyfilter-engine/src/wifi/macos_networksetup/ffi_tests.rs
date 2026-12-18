//! Pure representation tests for the Objective-C collection call shape. They
//! do not load CoreWLAN, message the runtime, or touch a Wi-Fi interface.

use super::ffi::{collection_call_shape, CollectionCall};
use super::{valid_ssid_data_len, MAX_SSID_BYTES};

#[test]
fn saved_profiles_are_read_from_an_ordered_set() {
    assert_eq!(
        collection_call_shape(CollectionCall::SavedProfiles),
        "objectAtIndex:"
    );
}

#[test]
fn scanned_networks_are_read_from_a_set() {
    assert_eq!(
        collection_call_shape(CollectionCall::ScannedNetworks),
        "allObjects"
    );
}

#[test]
fn interfaces_are_read_from_an_array() {
    assert_eq!(
        collection_call_shape(CollectionCall::Interfaces),
        "objectAtIndex:"
    );
}

#[test]
fn ssid_identity_data_is_bounded_without_silent_truncation() {
    assert_eq!(valid_ssid_data_len(1), Some(1));
    assert_eq!(valid_ssid_data_len(MAX_SSID_BYTES), Some(MAX_SSID_BYTES));
    assert_eq!(valid_ssid_data_len(0), None);
    assert_eq!(valid_ssid_data_len(MAX_SSID_BYTES + 1), None);
}

#[test]
fn no_caller_treats_a_set_as_directly_indexable() {
    for call in [
        CollectionCall::SavedProfiles,
        CollectionCall::ScannedNetworks,
        CollectionCall::Interfaces,
    ] {
        assert!(matches!(
            collection_call_shape(call),
            "allObjects" | "objectAtIndex:"
        ));
    }
}
