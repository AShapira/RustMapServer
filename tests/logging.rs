use std::process::Command;

#[test]
fn json_startup_failure_and_text_default() {
    for format in ["text", "json"] {
        let result = Command::new(env!("CARGO_BIN_EXE_enc-server"))
            .args(["--config", "tests/nonexistent-config.yaml"])
            .env("RUSTMAP_LOG_FORMAT", format)
            .output()
            .unwrap();
        assert!(!result.status.success());
        let stderr = String::from_utf8(result.stderr).unwrap();
        if format == "json" {
            let record: serde_json::Value = serde_json::from_str(&stderr).unwrap();
            assert_eq!(record["level"], "ERROR");
            assert!(record["timestamp"].is_string());
            assert!(record["message"]
                .as_str()
                .unwrap()
                .starts_with("enc-server:"));
        } else {
            assert!(stderr.starts_with("enc-server:"));
        }
    }
}
