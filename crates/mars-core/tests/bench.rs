#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::bench::{HORIZONS_S, compare};

/// The area has to be honest: near 95 %, not merely large. These seeds were
/// used neither for tuning nor for the published results.
#[test]
fn the_area_holds_about_95_percent_of_the_landings() {
    let scores = compare(50_000, 150, true).unwrap();
    assert_eq!(scores.len(), 2 * HORIZONS_S.len());
    for score in &scores {
        assert_eq!(score.flights, 150, "{score:?}");
        // With 150 flights, 95 % is uncertain by about 1.8 points.
        assert!(score.inside_percent >= 88.0, "{score:?}");
        // A huge area would hold everything and help nobody.
        assert!(
            score.median_radius_m < 3.0 * score.median_error_m,
            "{score:?}"
        );
    }
    // Closer to the ground there is less left to guess.
    for method in scores.chunks(HORIZONS_S.len()) {
        assert!(
            method
                .windows(2)
                .all(|w| w[0].median_error_m > w[1].median_error_m)
        );
        assert!(
            method
                .windows(2)
                .all(|w| w[0].median_radius_m > w[1].median_radius_m)
        );
    }
}

#[test]
fn the_same_seeds_give_the_same_scores() {
    assert_eq!(compare(1, 3, true), compare(1, 3, true));
}
