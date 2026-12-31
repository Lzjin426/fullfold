use super::*;

#[test]
fn hrefs_decode_the_base_and_resolve_relative_to_the_requested_collection() {
    let storage =
        WebDavStorage::new("https://example.test/dav/Team%20%E7%BB%84%25/", "", "").unwrap();
    let base = &storage.base_url;
    for (href, expected) in [
        ("/dav/Team%20%E7%BB%84%25", None),
        ("/dav/Team%20%E7%BB%84%25/", None),
        ("https://example.test/dav/Team%20%e7%bb%84%25", None),
        ("/dav/Team%20%E7%BB%84%25/sub/", Some("sub")),
        (
            "https://example.test/dav/Team%20%E7%BB%84%25/lib.json",
            Some("lib.json"),
        ),
        ("sub/", Some("sub")),
        ("sub/%E7%BB%84%201.json", Some("sub/组 1.json")),
    ] {
        assert_eq!(
            storage
                .href_to_relative_path(base, href)
                .unwrap()
                .as_deref(),
            expected,
            "{href}"
        );
    }
    let nested = base.join("sub/").unwrap();
    assert_eq!(
        storage
            .href_to_relative_path(&nested, "nested/file%5f1.json")
            .unwrap()
            .as_deref(),
        Some("sub/nested/file_1.json")
    );
}

#[test]
fn hrefs_can_refer_to_the_server_root_or_its_children() {
    let storage = WebDavStorage::new("https://example.test/", "", "").unwrap();
    let base = &storage.base_url;
    assert_eq!(storage.href_to_relative_path(base, "/").unwrap(), None);
    assert_eq!(
        storage
            .href_to_relative_path(base, "https://example.test")
            .unwrap(),
        None
    );
    assert_eq!(
        storage
            .href_to_relative_path(base, "/sub/a")
            .unwrap()
            .as_deref(),
        Some("sub/a")
    );
}

#[test]
fn hrefs_reject_unsafe_references_before_url_normalization() {
    let storage = WebDavStorage::new("https://example.test/dav/test/", "", "").unwrap();
    let base = &storage.base_url;
    for href in [
        "/dav/test-evil",
        "/dav/test-evil/file.json",
        "/dav/test%2Fevil",
        "/dav/test%2f",
        "/dav/elsewhere/../test/file.json",
        "../test/file.json",
        "sub/%2e%2E/file.json",
        "/dav/test/./file.json",
        "https://elsewhere.test/dav/test/",
        "https://example.test:444/dav/test/",
        "//elsewhere.test/dav/test/",
        "https://alice@example.test/dav/test/",
        "/dav/test/file%GG",
        "/dav/test/%",
        "/dav/test/%FF",
        "/dav/test/file%5Cname",
        "/dav/test\\file.json",
        "/dav/test/file%00",
        "/dav/test/file%09",
        "/dav/test/fi\tle.json",
        "\t/dav/test/",
        "/dav/test/?",
        "/dav/test/#",
    ] {
        assert!(
            storage.href_to_relative_path(base, href).is_err(),
            "{href:?}"
        );
    }
}

#[test]
fn propfind_xml_keeps_href_controls_visible_to_validation() {
    let storage = WebDavStorage::new("https://example.test/dav/test/", "", "").unwrap();
    for href in ["\t/dav/test/", "&#9;/dav/test/", "<![CDATA[\t/dav/test/]]>"] {
        let xml = format!(
            "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>{href}</D:href></D:response></D:multistatus>"
        );
        let entries = parse_multistatus(xml.as_bytes()).unwrap();
        assert_eq!(entries.len(), 1, "{href:?}");
        assert!(
            storage
                .href_to_relative_path(&storage.base_url, &entries[0].href)
                .is_err(),
            "{href:?}"
        );
    }
    let invalid_utf8 =
        b"<multistatus xmlns=\"DAV:\"><response><href><![CDATA[/dav/test/\xff]]></href></response></multistatus>";
    assert!(parse_multistatus(invalid_utf8).is_err());
}

#[test]
fn propfind_xml_ignores_collection_tags_outside_the_resource_type_path() {
    for (href, properties) in [
        ("/dav/file<collection/>", ""),
        ("/dav/file", "<collection/>"),
        (
            "/dav/file",
            "<propstat><prop><collection/></prop></propstat>",
        ),
        (
            "/dav/file",
            "<propstat><prop><other><collection/></other></prop></propstat>",
        ),
        (
            "/dav/file",
            "<propstat><prop><resourcetype><other><collection/></other></resourcetype></prop></propstat>",
        ),
        (
            "/dav/file",
            "<propstat><prop><resourcetype/><other><collection/></other></prop></propstat>",
        ),
        (
            "/dav/file",
            "<location><propstat><prop><resourcetype><collection/></resourcetype></prop></propstat></location>",
        ),
    ] {
        let xml = format!(
            r#"<multistatus xmlns="DAV:"><response><href>{href}</href>{properties}</response></multistatus>"#
        );
        let entries = parse_multistatus(xml.as_bytes()).unwrap();
        assert_eq!(entries.len(), 1, "{xml}");
        assert_eq!(entries[0].href, "/dav/file", "{xml}");
        assert!(!entries[0].is_collection, "{xml}");
    }
}

#[test]
fn propfind_xml_reads_standard_collection_types_per_response() {
    let entries = parse_multistatus(br#"
        <D:multistatus xmlns:D="DAV:">
          <D:response><D:href>/dav/a</D:href>
            <D:propstat><D:prop><D:resourcetype>
              <D:collection xmlns:D="urn:example:types"/><D:collection/>
            </D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response><D:href>/dav/file</D:href>
            <D:propstat><D:prop><D:resourcetype/></D:prop></D:propstat>
          </D:response>
          <response xmlns="DAV:"><href>/dav/b/</href>
            <propstat><prop><resourcetype><collection></collection></resourcetype></prop></propstat>
          </response>
        </D:multistatus>
    "#).unwrap();
    assert_eq!(entries.len(), 3);
    assert!(entries[0].is_collection);
    assert!(!entries[1].is_collection);
    assert!(entries[2].is_collection);
}

#[test]
fn propfind_xml_requires_dav_namespaces_for_document_and_addresses() {
    let xml = |root, response, href| {
        format!(
            r#"<{root} xmlns="DAV:" xmlns:x="urn:example:types"><{response}><{href}>/dav/test</{href}></{response}></{root}>"#
        )
    };
    for (root, response, href) in [
        ("x:multistatus", "response", "href"),
        ("multistatus", "response", "x:href"),
    ] {
        assert!(matches!(
            parse_multistatus(xml(root, response, href).as_bytes()),
            Err(CoreError::Corrupt(_))
        ));
    }
    let xml = xml("multistatus", "x:response", "href");
    assert!(parse_multistatus(xml.as_bytes()).unwrap().is_empty());
}

#[test]
fn propfind_xml_requires_dav_namespaces_throughout_the_collection_path() {
    for properties in [
        "<x:propstat><prop><resourcetype><collection/></resourcetype></prop></x:propstat>",
        "<propstat><x:prop><resourcetype><collection/></resourcetype></x:prop></propstat>",
        "<propstat><prop><x:resourcetype><collection/></x:resourcetype></prop></propstat>",
        "<propstat><prop><resourcetype><x:collection/></resourcetype></prop></propstat>",
        r#"<propstat><prop><resourcetype><collection xmlns=""/></resourcetype></prop></propstat>"#,
        r#"<propstat><prop><resourcetype><D:collection xmlns:D="urn:example:types"/></resourcetype></prop></propstat>"#,
    ] {
        let xml = format!(
            r#"<multistatus xmlns="DAV:" xmlns:D="DAV:" xmlns:x="urn:example:types"><response><href>/dav/test</href>{properties}</response></multistatus>"#
        );
        let entries = parse_multistatus(xml.as_bytes()).unwrap();
        assert_eq!(entries.len(), 1, "{xml}");
        assert!(!entries[0].is_collection, "{xml}");
    }
}
