fn main() {
    for (s, k) in [(10_000, true), (20_000, true), (10_000, false)] {
        println!("seeds {s} main {k}");
        for x in mars_core::bench::compare(s, 1000, k).unwrap_or_default() {
            println!(
                "{:?} {:>2}s n={} med {:.0} p95 {:.0} rad {:.0} in {:.1}%",
                x.method,
                x.seconds_before,
                x.flights,
                x.median_error_m,
                x.p95_error_m,
                x.median_radius_m,
                x.inside_percent
            );
        }
    }
}
