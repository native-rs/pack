use native_contracts::{
    Action, CaptureMode, ConflictPolicy, Error, Request, TransferMode, encode_frame, read_frame,
};
use serde_json::json;
use std::io::Cursor;

const ID: &str = "d44ebfed-6790-4174-9f22-be98fc0e11eb";

#[test]
fn versioned_actions_round_trip_on_a_stream() {
    let request = Request::new(
        ID,
        "native.run",
        Action::CaptureOpen {
            mode: CaptureMode::Region,
        },
    )
    .unwrap();
    let first = encode_frame(&request).unwrap();
    let mut stream = Cursor::new([first.clone(), first].concat());
    assert_eq!(read_frame(&mut stream).unwrap(), request);
    assert_eq!(read_frame(&mut stream).unwrap(), request);
}

#[test]
fn rejects_unknown_actions_major_versions_and_large_allocations() {
    let mut request = json!({
        "protocol": {"major": 2, "minor": 0},
        "request_id": ID,
        "sender": "native.run",
        "action": "srez.capture.open",
        "action_version": 1,
        "arguments": {"mode": "region"}
    });
    assert!(matches!(
        Request::decode(&serde_json::to_vec(&request).unwrap()),
        Err(Error::UnsupportedProtocol)
    ));
    request["protocol"]["major"] = 1.into();
    request["action"] = "run.shell".into();
    assert!(matches!(
        Request::decode(&serde_json::to_vec(&request).unwrap()),
        Err(Error::UnknownAction)
    ));
    let mut big = Cursor::new(u32::MAX.to_le_bytes());
    assert!(matches!(read_frame(&mut big), Err(Error::FrameSize)));
}

#[test]
fn path_can_send_a_typed_flow_operation_without_accepting_device_paths() {
    let action = |source: &str| Action::TransferSubmit {
        operation_id: ID.into(),
        mode: TransferMode::Move,
        sources: vec![source.into()],
        destination: r"\\server\share\Архив".into(),
        conflict: ConflictPolicy::KeepBoth,
    };
    let request = Request::new(ID, "native.path", action(r"C:\Проекты\План.md")).unwrap();
    assert_eq!(
        read_frame(&mut Cursor::new(encode_frame(&request).unwrap())).unwrap(),
        request
    );
    for path in [
        "relative.txt",
        r"\\.\PhysicalDrive0",
        r"\\?\GLOBALROOT\Device\Harddisk0",
    ] {
        assert!(matches!(
            Request::new(ID, "native.path", action(path)),
            Err(Error::Arguments)
        ));
    }
}

#[test]
fn pack_open_validates_a_zip_path_and_uses_one_length_header() {
    use native_contracts::encode_payload;

    let open = |path: &str| {
        Request::new(
            ID,
            "native.path",
            Action::OpenArchive {
                archive: path.into(),
            },
        )
    };
    for path in [r"C:\Мои файлы\Отчёт.ZIP", r"\\server\share\Проект.zip"] {
        let request = open(path).unwrap();
        let data = encode_payload(&request).unwrap();
        assert_eq!(Request::decode(&data).unwrap(), request);
        assert_eq!(&encode_frame(&request).unwrap()[4..], data);
    }
    for path in ["relative.zip", r"C:\test.txt", r"C:\.zip", r"C:\x.zip\"] {
        assert!(matches!(open(path), Err(Error::Arguments)));
    }
}

#[test]
fn bridge_responses_must_match_the_pending_request() {
    use native_contracts::{MAX_FRAME, Response, Status};

    let request = Request::new(ID, "native.run", Action::Hello {}).unwrap();
    let mut response = Response {
        request_id: request.request_id.clone(),
        status: Status::Ok,
        result: Some(String::from("ready")),
    };
    let bytes = response.encode_payload().unwrap();
    assert_eq!(
        Response::<String>::decode(&bytes, &request).unwrap(),
        response
    );
    response.request_id = "00000000-0000-0000-0000-000000000000".into();
    let other = response.encode_payload().unwrap();
    assert!(matches!(
        Response::<String>::decode(&other, &request),
        Err(Error::RequestId)
    ));
    response.result = Some("x".repeat(MAX_FRAME));
    assert!(matches!(response.encode_payload(), Err(Error::FrameSize)));
    assert!(matches!(
        Response::<String>::decode(&vec![0; MAX_FRAME + 1], &request),
        Err(Error::FrameSize)
    ));
}
