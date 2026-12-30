//! Downloading a release from a stand-in for GitHub.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};
use skipper_server::download::{ReleaseList, ReleasedProgram, Releases, public_key};
use skipper_server::identity::hex;

type Files = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

/// Serves files over plain HTTP. The signature has to be enough by itself.
fn serve(files: Files) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let request = lines.next().unwrap().unwrap();
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let path = request.split(' ').nth(1).unwrap().trim_start_matches('/');
            let (status, body) = match files.lock().unwrap().get(path) {
                Some(body) => ("200 OK", body.clone()),
                None => ("404 Not Found", Vec::new()),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    address
}

#[test]
fn only_a_signed_newer_server_is_used() {
    let key = Ed25519KeyPair::generate().unwrap();
    let program = b"the new server".to_vec();
    let released = ReleasedProgram {
        file: "skipper-server-here".into(),
        sha256: hex(&Sha256::digest(&program)),
    };
    let list = ReleaseList {
        version: "1.2.0".parse().unwrap(),
        programs: BTreeMap::from([(env!("SKIPPER_TARGET").to_owned(), released)]),
    };
    let list = serde_json::to_vec(&list).unwrap();
    let signature = STANDARD.encode(key.sign(&list)) + "\n";
    let good = BTreeMap::from([
        ("server.json".to_owned(), list.clone()),
        ("server.json.sig".to_owned(), signature.into_bytes()),
        ("skipper-server-here".to_owned(), program.clone()),
    ]);
    let files: Files = Arc::new(Mutex::new(good.clone()));
    let releases = Releases {
        address: serve(files.clone()),
        public_key: key.public_key().as_ref().to_vec(),
    };
    let folder = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let download = |own: &str| {
        let own = own.parse().unwrap();
        runtime.block_on(releases.download_newer(&own, folder.path()))
    };

    let path = download("1.1.9").unwrap().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), program);
    assert!(download("1.2.0").unwrap().is_none());
    assert!(download("1.10.0").unwrap().is_none());

    let refusal = |file: &str, content: Vec<u8>| {
        let _ = std::fs::remove_file(&path);
        *files.lock().unwrap() = good.clone();
        files.lock().unwrap().insert(file.to_owned(), content);
        let error = download("1.1.9").unwrap_err();
        assert!(!path.exists(), "a refused download was kept");
        format!("{error:#}")
    };
    let error = refusal("skipper-server-here", b"another server".to_vec());
    assert!(error.contains("not what Skipper released"), "{error}");
    let changed = String::from_utf8(list).unwrap().replace("1.2.0", "1.3.0");
    let error = refusal("server.json", changed.into_bytes());
    assert!(error.contains("not signed by Skipper"), "{error}");
    let other = Ed25519KeyPair::generate().unwrap();
    let signature = STANDARD.encode(other.sign(&good["server.json"]));
    let error = refusal("server.json.sig", signature.into_bytes());
    assert!(error.contains("not signed by Skipper"), "{error}");
    let error = refusal("server.json.sig", b"!".to_vec());
    assert!(error.contains("cannot be read"), "{error}");
}

#[test]
fn the_built_in_key_is_a_key() {
    assert_eq!(public_key().unwrap().len(), 32);
}
