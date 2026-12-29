#[cfg(debug_assertions)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() != Some("--observe") {
        return Err("Pass --observe to sample read-only Core Audio calls".into());
    }
    let mut samples = std::collections::BTreeMap::<String, Vec<u128>>::new();
    jack_audio::Audio::new(|| {})?
        .read_timings(|name, ns| samples.entry(name.to_owned()).or_default().push(ns))?;
    println!("operation,samples,p50_ns,p95_ns");
    for (name, mut values) in samples {
        values.sort_unstable();
        let n = values.len();
        println!(
            "{name},{n},{},{}",
            values[(n - 1) / 2],
            values[(95 * n).div_ceil(100) - 1]
        );
    }
    Ok(())
}
#[cfg(not(debug_assertions))]
fn main() {
    eprintln!("Read timings are available in development builds only.");
    std::process::exit(1);
}
