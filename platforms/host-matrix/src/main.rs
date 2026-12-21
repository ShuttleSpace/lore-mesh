fn main() {
    let rows = [
        lo_host_native::status(),
        lo_host_apple::status(),
        lo_host_android::status(),
        lo_host_ohos::status(),
        lo_host_web::status(),
    ];
    let body = rows
        .iter()
        .map(|s| s.to_json())
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "{{\"schema_version\":\"1.0\",\"independent_stable_gates\":true,\"adapters\":[{body}]}}"
    );
}
