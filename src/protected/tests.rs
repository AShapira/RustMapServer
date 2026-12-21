use super::*;

#[test]
fn reject_malformed_permits_and_future_updates() {
    assert!(Permit::parse("not-a-permit", TEST_HW_ID).is_err());
    let issued = NaiveDate::from_ymd_opt(2002, 11, 8).unwrap();
    assert!(check_issue_date(issued, issued).is_ok());
    assert!(check_issue_date(issued.pred_opt().unwrap(), issued).is_err());
    assert!(crypto::public_key(b"no trusted public key").is_err());
}

#[test]
fn parse_product_extent_and_latest_update() {
    let records = b":CONTENT FULL\r\n:ENC\r\nAA5TEST0.000,20010101,2,20020202,4,1,63.0,7.75,63.25,8.0,\r\n:ECS\r\n";
    let list = product_list(records).unwrap();
    assert_eq!(list["AA5TEST0"].bounds, [7.75, 63.0, 8.0, 63.25]);
    assert_eq!((list["AA5TEST0"].edition, list["AA5TEST0"].update), (2, 4));
}

fn fixture_path() -> std::path::PathBuf {
    std::env::var_os("IHO_S63_TEST_ARCHIVE")
        .expect("set IHO_S63_TEST_ARCHIVE to the Appendix 1 v1.5 original ZIP")
        .into()
}

#[test]
#[ignore = "requires IHO_S63_TEST_ARCHIVE"]
fn iho_test_data_signed_decode_and_updates() {
    let mut exchange = IhoTestExchange::open(&fixture_path()).unwrap();
    assert_eq!(exchange.ids().collect::<Vec<_>>(), ["NO4D0512", "NO5F1615"]);
    for id in exchange.ids() {
        let cell = exchange.decode(id).unwrap();
        assert!(!cell.features.is_empty());
        assert_eq!(cell.meta.id, id);
        assert_eq!(
            (cell.meta.edition, cell.meta.update),
            if id == "NO4D0512" { (3, 0) } else { (4, 1) }
        );
        let warnings = exchange.warnings(id);
        assert!(warnings.iter().any(|line| line == TEST_WARNING));
        assert!(warnings.iter().any(|line| line.starts_with("SSE 25:")));
        assert!(!warnings.iter().any(|line| line.starts_with("SSE 27:")));
    }
    assert!(exchange.decode("unlicensed").is_err());
    // A new product listing can require a newer update than the installed cell.
    exchange.charts.get_mut("NO5F1615").unwrap().product.update = 2;
    assert!(exchange
        .warnings("NO5F1615")
        .iter()
        .any(|line| line.starts_with("SSE 27:")));
}

#[test]
#[ignore = "requires IHO_S63_TEST_ARCHIVE"]
fn iho_test_data_authentication_and_integrity_failures() {
    let mut zip = ZipArchive::new(File::open(fixture_path()).unwrap()).unwrap();
    let read = |z: &mut ZipArchive<File>, name: &str| member(z, name, MAX_CLEAR).unwrap();
    let authority = crypto::public_key(&read(&mut zip, TRUST_PATH)).unwrap();
    let encrypted = read(&mut zip, &format!("{ROOT}/NO4D0512.000"));
    let valid_signature = read(&mut zip, &format!("{ROOT}/NOLD0512.000"));
    crypto::verify_cell(&authority, &valid_signature, &encrypted).unwrap();

    let bad_cert = read(
        &mut zip,
        "S-63 Test 3.6/Erroneous signature file NOLD0512.000",
    );
    assert!(crypto::verify_cell(&authority, &bad_cert, &encrypted)
        .unwrap_err()
        .starts_with("SSE 06"));
    let bad_sig = read(&mut zip, "S-63 Test 4.3/ENC_ROOT/NOLD0512.000");
    assert!(crypto::verify_cell(&authority, &bad_sig, &encrypted)
        .unwrap_err()
        .starts_with("SSE 09"));
    let bad_cell = read(&mut zip, "S-63 Test 5.5/Erroneous NO4D0512.000");
    assert!(crypto::verify_cell(&authority, &valid_signature, &bad_cell).is_err());

    let permits = read(&mut zip, PERMITS_PATH);
    let record = enc_section(&permits)
        .unwrap()
        .next()
        .unwrap()
        .split(',')
        .next()
        .unwrap();
    assert!(Permit::parse(record, b"99999").is_err());
    let (_, permit) = Permit::parse(record, TEST_HW_ID).unwrap();
    let bad_permits = read(&mut zip, "S-63 Test 2.3/Extended Permit Files/permit.txt");
    assert!(enc_section(&bad_permits).unwrap().any(|l| Permit::parse(
        l.split(',').next().unwrap(),
        TEST_HW_ID
    )
    .is_err()));
    let expired = read(&mut zip, "S-63 Test 2.4/Extended Permit Files/permit.txt");
    let record = enc_section(&expired)
        .unwrap()
        .next()
        .unwrap()
        .split(',')
        .next()
        .unwrap();
    let (_, expired) = Permit::parse(record, TEST_HW_ID).unwrap();
    assert!(check_issue_date(
        expired.expires,
        NaiveDate::from_ymd_opt(2002, 11, 8).unwrap()
    )
    .is_err());

    let clear = permit
        .unpack("NO4D0512.000", &encrypted, 0xbe92e89d)
        .unwrap();
    pinned(
        &clear,
        "f06252007a5c3fe6e4fd72742c12b60469e6a752f2e90574a7ce3435b26da614",
        "mismatch with official clear fixture",
    )
    .unwrap();
    assert!(permit
        .unpack("NO4D0512.000", &encrypted, 0xbe92e89d ^ 1)
        .is_err());
}

#[test]
#[ignore = "requires IHO_S63_TEST_ARCHIVE"]
fn iho_alternate_edition_and_multiple_signers() {
    if let Some(directory) = std::env::var_os("IHO_S63_TEST_72_DIRECTORY") {
        let exchange = IhoTestExchange::open_directory(Path::new(&directory)).unwrap();
        assert_eq!(exchange.ids().collect::<Vec<_>>(), ["NO4H0711", "NO5E0811"]);
        assert_eq!(exchange.decode("NO5E0811").unwrap().meta.update, 1);
    }
    let mut zip = ZipArchive::new(File::open(fixture_path()).unwrap()).unwrap();
    for (set, permit_path, cases) in [
        (
            "S-63 Test 5.3",
            PERMITS_PATH,
            [("NO4D0512", 3, 0), ("NO5F1615", 5, 0)],
        ),
        (
            "S-63 Test 7.2",
            "S-63 Test 7.2/Cell Permit files/Extended Permit Files/permit.txt",
            [("NO4H0711", 6, 1), ("NO5E0811", 3, 1)],
        ),
    ] {
        let trust = member(&mut zip, TRUST_PATH, 4096).unwrap();
        let permits = member(&mut zip, permit_path, 65536).unwrap();
        let ex = IhoTestExchange::from_exchange(&trust, &permits, |p, limit| {
            member(&mut zip, &format!("{set}/Encrypted/{p}"), limit)
        })
        .unwrap();
        for (id, edition, update) in cases {
            let c = ex.decode(id).unwrap();
            assert_eq!((c.meta.edition, c.meta.update), (edition, update));
        }
    }
}

#[test]
#[ignore = "requires IHO_S63_TEST_ARCHIVE"]
fn iho_mismatched_catalogue_detected_before_publication() {
    let mut zip = ZipArchive::new(File::open(fixture_path()).unwrap()).unwrap();
    let trust = member(&mut zip, TRUST_PATH, 4096).unwrap();
    let permits = member(&mut zip, PERMITS_PATH, 65536).unwrap();
    let result = IhoTestExchange::from_exchange(&trust, &permits, |p, limit| {
        let mut bytes = member(&mut zip, &format!("S-63 Test 5.1/Encrypted/{p}"), limit)?;
        if p.ends_with("CATALOG.031") {
            let at = bytes
                .windows(13)
                .position(|w| w == b"ISDT=20030519")
                .unwrap();
            bytes[at + 12] = b'8';
        }
        Ok(bytes)
    });
    assert!(result.err().unwrap().contains("signed cell metadata"));
}

#[test]
fn reject_update_gaps_and_reissues_with_mixed_editions() {
    let part = |number, update, edition| {
        (
            Delivery {
                path: String::new(),
                name: String::new(),
                signature: String::new(),
                number,
                update,
                edition,
                issued: NaiveDate::from_ymd_opt(2020, 1, 1).unwrap(),
                crc32: 0,
            },
            Vec::new(),
        )
    };
    assert!(exchange::validate_sequence(&mut [part(0, 0, 2), part(2, 2, 2)]).is_err());
    assert!(exchange::validate_sequence(&mut [part(0, 0, 2), part(1, 1, 3)]).is_err());
    assert!(exchange::validate_sequence(&mut [part(0, 4, 2), part(5, 5, 2)]).is_ok());
}
