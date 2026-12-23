mod controller;
mod hardening_m7;
mod receiver_js;

use glam::{DQuat, DVec3};
use m4d_render::GpuContext;
use m4d_vr::{BTN_GRIP, BTN_TRIGGER, ControllerSample, GRIP_CONTACT_OFFSET_M};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::sync::OnceLock;

static SHARED_GPU: OnceLock<GpuContext> = OnceLock::new();

pub(crate) fn shared_gpu() -> &'static GpuContext {
    SHARED_GPU.get_or_init(|| GpuContext::new_headless().expect("headless GPU"))
}

#[derive(Debug)]
pub(crate) struct AcceptAnyCert;

impl ServerCertVerifier for AcceptAnyCert {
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

pub(crate) fn hand_with_tip_at(tip_room: DVec3, buttons: u16) -> ControllerSample {
    let pos = tip_room - GRIP_CONTACT_OFFSET_M;
    let rot = DQuat::IDENTITY;
    ControllerSample {
        connected: true,
        grip_pos: [pos.x as f32, pos.y as f32, pos.z as f32],
        grip_rot: [rot.x as f32, rot.y as f32, rot.z as f32, rot.w as f32],
        aim_pos: [pos.x as f32, pos.y as f32, pos.z as f32],
        aim_rot: [rot.x as f32, rot.y as f32, rot.z as f32, rot.w as f32],
        trigger: if (buttons & BTN_TRIGGER) != 0 {
            1.0
        } else {
            0.0
        },
        grip: if (buttons & BTN_GRIP) != 0 { 1.0 } else { 0.0 },
        thumbstick: [0.0, 0.0],
        buttons,
    }
}
