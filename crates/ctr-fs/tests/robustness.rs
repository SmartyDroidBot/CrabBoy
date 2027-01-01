//! Property tests: malformed container data returns errors, never panics.

use ctr_fs::{firm::Firm, ncch::Ncch, threedsx::ThreeDsx, ImageKind};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn arbitrary_bytes_never_panic(data in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let _ = ImageKind::detect(&data);
        let _ = Firm::parse(&data);
        let _ = Ncch::parse(&data);
        let _ = ThreeDsx::parse(&data);
    }

    #[test]
    fn truncated_magics_never_panic(data in proptest::collection::vec(any::<u8>(), 0..8)) {
        let _ = ImageKind::detect(&data);
        let _ = Firm::parse(&data);
    }
}
