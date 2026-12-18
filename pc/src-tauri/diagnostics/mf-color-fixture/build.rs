// Diagnostic-only mutation of a generated source copy. Production is unchanged.
fn main() {
    let source = "../../src/mf_encoder.rs";
    println!("cargo:rerun-if-changed={source}");
    let source = std::fs::read_to_string(source).expect("production MF source").replace("\r\n", "\n");
    let needle = "    set_sdr_color_attributes(&media_type)?;";
    assert_eq!(source.matches(needle).count(), 2);
    let source = source.replacen(needle, "    if !matches!(std::env::var(\"UBERDISPLAY_MF_FIXTURE_MODE\").as_deref(), Ok(\"baseline\")) { set_sdr_color_attributes(&media_type)?; } // diagnostic input mode", 1);
    // Replace the exact second unmodified whole line, not the conditional's inline call.
    let output_line = "\n    set_sdr_color_attributes(&media_type)?;\n";
    assert_eq!(source.matches(output_line).count(), 1);
    let source = source.replace(output_line, "\n    if matches!(std::env::var(\"UBERDISPLAY_MF_FIXTURE_MODE\").as_deref(), Ok(\"full\")) { set_sdr_color_attributes(&media_type)?; }\n");
    let directory = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(directory.join("mf_encoder_probe.rs"), source).expect("fixture source");
}
