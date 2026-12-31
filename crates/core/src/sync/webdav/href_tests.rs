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
            "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>{href}</D:href><D:propstat><D:prop><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"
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
    for (href, outside_group, properties) in [
        ("/dav/file<collection/>", "", "<resourcetype/>"),
        ("/dav/file", "<collection/>", "<resourcetype/>"),
        ("/dav/file", "", "<resourcetype/><collection/>"),
        (
            "/dav/file",
            "",
            "<resourcetype/><other><collection/></other>",
        ),
        (
            "/dav/file",
            "",
            "<resourcetype><other><collection/></other></resourcetype>",
        ),
        (
            "/dav/file",
            "<location><propstat><prop><resourcetype><collection/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat></location>",
            "<resourcetype/>",
        ),
    ] {
        let xml = format!(
            r#"<multistatus xmlns="DAV:"><response><href>{href}</href>{outside_group}<propstat><prop>{properties}</prop><status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"#
        );
        let entries = parse_multistatus(xml.as_bytes()).unwrap();
        assert_eq!(entries.len(), 1, "{xml}");
        assert_eq!(entries[0].href, "/dav/file", "{xml}");
        assert!(!entries[0].is_collection, "{xml}");
    }
}

#[test]
fn propfind_xml_reads_standard_collection_types_per_response() {
    let entries = parse_multistatus(
        br#"
        <D:multistatus xmlns:D="DAV:">
          <D:response><D:href>/dav/a</D:href>
            <D:propstat><D:prop><D:resourcetype>
              <D:collection xmlns:D="urn:example:types"/><D:collection/>
            </D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>
          </D:response>
          <D:response><D:href>/dav/file</D:href>
            <D:propstat><D:prop><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>
          </D:response>
          <response xmlns="DAV:"><href>/dav/b/</href>
            <propstat><prop><resourcetype><collection></collection></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat>
          </response>
        </D:multistatus>
    "#,
    )
    .unwrap();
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
    for (properties, type_confirmed) in [
        (
            "<x:propstat><prop><resourcetype><collection/></resourcetype></prop><status>HTTP/1.1 200 OK</status></x:propstat>",
            false,
        ),
        (
            "<propstat><x:prop><resourcetype><collection/></resourcetype></x:prop><status>HTTP/1.1 200 OK</status></propstat>",
            false,
        ),
        (
            "<propstat><prop><x:resourcetype><collection/></x:resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat>",
            false,
        ),
        (
            "<propstat><prop><resourcetype><x:collection/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat>",
            true,
        ),
        (
            r#"<propstat><prop><resourcetype><collection xmlns=""/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat>"#,
            true,
        ),
        (
            r#"<propstat><prop><resourcetype><D:collection xmlns:D="urn:example:types"/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat>"#,
            true,
        ),
    ] {
        let xml = format!(
            r#"<multistatus xmlns="DAV:" xmlns:D="DAV:" xmlns:x="urn:example:types"><response><href>/dav/test</href>{properties}</response></multistatus>"#
        );
        match parse_multistatus(xml.as_bytes()) {
            Ok(entries) if type_confirmed => {
                assert_eq!(entries.len(), 1, "{xml}");
                assert!(!entries[0].is_collection, "{xml}");
            }
            Err(CoreError::Corrupt(message)) if !type_confirmed => {
                assert!(message.contains("资源类型未确认"), "{xml}: {message}");
            }
            result => panic!("{xml}: {result:?}"),
        }
    }
}

#[test]
fn propfind_xml_requires_success_in_the_propstat_that_contains_resourcetype() {
    let successful_other = "<propstat><prop><displayname>Test</displayname></prop><status>HTTP/1.1 200 OK</status></propstat>";
    let confirmed_neighbor = "<response><href>/dav/neighbor</href><propstat><prop><resourcetype/></prop><status>HTTP/1.1 200 OK</status></propstat></response>";
    let collection = "<resourcetype><collection/></resourcetype>";
    let file = "<resourcetype/>";
    for (property, status) in [
        (collection, "<status>HTTP/1.1 403 Forbidden</status>"),
        (file, "<status>HTTP/1.1 403 Forbidden</status>"),
        (file, "<status>HTTP/1.1 404 Not Found</status>"),
        (collection, ""),
        (file, "<status>HTTP/1.1 unknown</status>"),
        (file, "<status>NOT-HTTP 200 OK</status>"),
        (collection, "<status>HTTP/01.1 200 OK</status>"),
        (collection, "<status>HTTP/1.10 200 OK</status>"),
        (file, "<status>HTTP/1.1 0200 OK</status>"),
        (
            file,
            "<status>HTTP/1.1 200 OK\nHTTP/1.1 403 Forbidden</status>",
        ),
        (file, "<status>HTTP/1.1 200 <x:other/></status>"),
        (file, "<x:status>HTTP/1.1 200 OK</x:status>"),
        ("<getetag/>", "<status>HTTP/1.1 200 OK</status>"),
    ] {
        let xml = format!(
            r#"<multistatus xmlns="DAV:" xmlns:x="urn:test">{confirmed_neighbor}<response><href>/dav/test</href>{successful_other}<propstat><prop>{property}</prop>{status}</propstat></response></multistatus>"#
        );
        assert!(
            matches!(parse_multistatus(xml.as_bytes()), Err(CoreError::Corrupt(message)) if message.contains("资源类型未确认")),
            "{xml}"
        );
    }
}

#[test]
fn propfind_xml_uses_the_confirmed_type_alongside_unrelated_property_failures() {
    let xml = br#"
        <d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/test</d:href>
          <d:propstat><d:prop><d:displayname/></d:prop><d:status>HTTP/1.1 403 Forbidden</d:status></d:propstat>
          <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop>
            <d:status><![CDATA[HTTP/1.1 299 Success]]></d:status>
          </d:propstat>
          <d:propstat><d:prop><d:getetag/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
        </d:response></d:multistatus>
    "#;
    let entries = parse_multistatus(xml).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].is_collection);
}

#[test]
fn propstat_status_requires_exact_http_status_line_syntax() {
    for (line, code) in [
        ("HTTP/1.1 200 OK", 200),
        ("HTTP/1.0 204 ", 204),
        ("HTTP/1.1 403 Forbidden", 403),
    ] {
        assert_eq!(parse_propstat_status(line), Some(code), "{line:?}");
    }
    for line in [
        "HTTP/01.1 200 OK",
        "HTTP/1.10 200 OK",
        "HTTP/1.1 20 OK",
        "HTTP/1.1 2000 OK",
        "HTTP/1.1200 OK",
        "HTTP/1.1 200OK",
        "HTTP/1.1 200",
        "HTTP/1.1\t200 OK",
        "HTTP/1.1  200 OK",
        "HTTP/1.1 200\tOK",
        "HTTP/1.1 200 O\u{7f}K",
        "HTTP/1.1 200 OK\n",
    ] {
        assert_eq!(parse_propstat_status(line), None, "{line:?}");
    }
}
