#[allow(dead_code)]
#[path = "../common/mod.rs"]
mod common;

mod lan_hardening;
mod rois;
mod session;

use common::E2eApp;
use glam::{Quat, Vec3};
use m4d_vr::compute_menu_quad_pose;
use m4d_vr::lan::protocol::ControllerSample;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

#[derive(Debug)]
struct AcceptSelfSigned;

impl ServerCertVerifier for AcceptSelfSigned {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::ED25519,
        ]
    }
}

pub(crate) fn tls_client_config() -> Arc<ClientConfig> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Arc::new(
        ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptSelfSigned))
            .with_no_client_auth(),
    )
}

pub(crate) fn http_get_tls(port: u16, path: &str, cfg: &Arc<ClientConfig>) -> Vec<u8> {
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let server_name = ServerName::try_from("localhost").unwrap();
    let conn = ClientConnection::new(Arc::clone(cfg), server_name).unwrap();
    let mut stream = StreamOwned::new(conn, tcp);
    let req = format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut resp = Vec::new();
    let _ = stream.read_to_end(&mut resp);
    resp
}

pub(crate) fn parse_port_and_pin(app: &E2eApp) -> (u16, String) {
    let url = app
        .find_text_containing("https://")
        .expect("VR desktop UI must display https:// pairing URL")
        .0;
    let port: u16 = url
        .rsplit(':')
        .next()
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let pin_label = app
        .find_text_containing("PIN")
        .expect("VR desktop UI must display 6-digit PIN")
        .0;
    let pin = pin_label.split_whitespace().last().unwrap().to_string();
    assert_eq!(pin.len(), 6);
    (port, pin)
}

pub(crate) fn hands_aiming_at_menu(head_pos: [f32; 3]) -> [ControllerSample; 2] {
    let left_hand = ControllerSample {
        connected: true,
        grip_pos: [-0.25, 1.25, -0.45],
        grip_rot: [0.0, 0.0, 0.0, 1.0],
        aim_pos: [-0.25, 1.25, -0.45],
        aim_rot: [0.0, 0.0, 0.0, 1.0],
        ..ControllerSample::default()
    };
    let quad = compute_menu_quad_pose(&left_hand, Vec3::from_array(head_pos));
    let aim_origin = Vec3::new(0.25, 1.30, -0.10);
    let dir = (quad.pos - aim_origin).normalize();
    let rot = Quat::from_rotation_arc(Vec3::NEG_Z, dir);
    let right_hand = ControllerSample {
        connected: true,
        grip_pos: aim_origin.to_array(),
        grip_rot: rot.to_array(),
        aim_pos: aim_origin.to_array(),
        aim_rot: rot.to_array(),
        ..ControllerSample::default()
    };
    [left_hand, right_hand]
}
