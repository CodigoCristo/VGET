//! Cuánto pesará el archivo final.
//!
//! - Sin convertir: lo que dice yt-dlp de cada formato (`filesize` o
//!   `filesize_approx`) o, si no lo dice, su tasa de bits por la duración.
//! - Al convertir: FFmpeg trabaja por calidad (CRF/CQ), no por tamaño, así que
//!   el peso depende de cuánto se mueve la imagen: con los mismos ajustes, un
//!   concierto pesa 4 veces más que una animación. Se estima con un modelo:
//!   un H.264 1080p30 a calidad 23 ronda los 3,7 Mbps; la tasa crece con los
//!   píxeles por segundo a la potencia 0,75, se reduce a la mitad cada 6
//!   puntos de calidad y cambia según el códec y el codificador. Por eso se
//!   muestra como rango (la mitad / el doble). Calibrado con conversiones
//!   reales (NVENC, x264 y SVT-AV1) de un reel de 1440×2560 y de un 1080p60.
//!   Durante la conversión la cola proyecta el tamaño real (ver queue.rs).

use crate::form::Engine;
use crate::hw::{Codec, Provider};

/// Bytes de algo de `kbps` durante `seconds`.
pub fn bytes(kbps: f64, seconds: f64) -> u64 {
    (kbps.max(0.0) * 1000.0 / 8.0 * seconds.max(0.0)) as u64
}

/// kbps que dejará FFmpeg al convertir un video de `width`×`height` a `fps`.
pub fn converted_kbps(
    codec: Codec,
    engine: Engine,
    quality: u8,
    width: u64,
    height: u64,
    fps: f64,
) -> f64 {
    const BASE_KBPS: f64 = 3700.0;
    const BASE_PIXELS: f64 = 1920.0 * 1080.0 * 30.0;
    let pixels = (width * height) as f64 * fps.clamp(1.0, 240.0);
    let size = (pixels / BASE_PIXELS).powf(0.75);
    let quality = 2f64.powf((23.0 - f64::from(quality)) / 6.0);
    // Al mismo número: H.265 comprime más que H.264; el CRF de SVT-AV1 va en
    // otra escala (32 en AV1 se parece a 22 en H.264) y pesa algo más.
    let codec = match codec {
        Codec::H264 => 1.0,
        Codec::Hevc => 0.7,
        Codec::Av1 => 1.2,
    };
    // Las GPU comprimen menos que el procesador; con QP fijo (AMD, Intel) más aún.
    let engine = match engine {
        Engine::Cpu { speed } => [1.15, 1.0, 0.92][speed.min(2)],
        Engine::Gpu { provider, .. } => match provider {
            Provider::Nvenc => 1.8,
            Provider::VideoToolbox => 1.8,
            Provider::Amf | Provider::Vaapi => 2.0,
        },
    };
    BASE_KBPS * size * quality * codec * engine
}

/// El rango que se muestra alrededor de una estimación de conversión: de la
/// mitad al doble (lo que varía de un video quieto a uno con mucho movimiento).
pub fn range(estimate: u64) -> (u64, u64) {
    let e = estimate as f64;
    ((e * 0.5) as u64, (e * 2.0) as u64)
}

/// "7–15 MB" o "1.1–2.6 GB", con la misma unidad para los dos.
pub fn range_label(low: u64, high: u64) -> String {
    let mb = |b: u64| b as f64 / 1_000_000.0;
    let number = |v: f64| {
        if v >= 10.0 {
            format!("{v:.0}")
        } else {
            format!("{v:.1}")
        }
    };
    if mb(high) >= 1000.0 {
        format!(
            "{}–{} GB",
            number(mb(low) / 1000.0),
            number(mb(high) / 1000.0)
        )
    } else {
        format!("{}–{} MB", number(mb(low)), number(mb(high)))
    }
}

/// "30000/1001" → 29.97
pub fn fps(rate: &str) -> Option<f64> {
    match rate.split_once('/') {
        Some((a, b)) => {
            let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
            (b > 0.0).then(|| a / b)
        }
        None => rate.parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_point() {
        let kbps = converted_kbps(Codec::H264, Engine::Cpu { speed: 1 }, 23, 1920, 1080, 30.0);
        assert!((kbps - 3700.0).abs() < 1.0);
        // 6 puntos más de calidad: la mitad.
        let half = converted_kbps(Codec::H264, Engine::Cpu { speed: 1 }, 29, 1920, 1080, 30.0);
        assert!((half - 1850.0).abs() < 1.0);
        // Orientación no importa: los mismos píxeles.
        let vertical = converted_kbps(Codec::H264, Engine::Cpu { speed: 1 }, 23, 1080, 1920, 30.0);
        assert!((vertical - kbps).abs() < 0.001);
    }

    #[test]
    fn the_reel_from_facebook() {
        // 35 s a 1440×2560, H.264 con NVENC a 32 (el ejemplo de la pantalla).
        let engine = Engine::Gpu {
            provider: Provider::Nvenc,
            decode: None,
            device: None,
        };
        let video = bytes(
            converted_kbps(Codec::H264, engine, 32, 1440, 2560, 30.0),
            35.0,
        );
        let total = video + bytes(192.0, 35.0);
        let (low, high) = range(total);
        // Real: 28.8 MB.
        assert_eq!(range_label(low, high), "8.4–33 MB");
    }

    /// Las conversiones medidas caen todas dentro del rango.
    #[test]
    fn measured_conversions_fall_inside() {
        let cpu = Engine::Cpu { speed: 1 };
        let nvenc = Engine::Gpu {
            provider: Provider::Nvenc,
            decode: None,
            device: None,
        };
        // (códec, motor, calidad, ancho, alto, fps, segundos, MB reales)
        let cases = [
            (Codec::H264, nvenc, 32, 1440, 2560, 30.0, 35.2, 28.8),
            (Codec::H264, nvenc, 22, 1440, 2560, 30.0, 35.2, 81.4),
            (Codec::H264, cpu, 22, 1440, 2560, 30.0, 35.2, 56.4),
            (Codec::Hevc, nvenc, 22, 1440, 2560, 30.0, 35.2, 62.5),
            (Codec::H264, cpu, 22, 1920, 1080, 60.0, 30.0, 13.6),
            (Codec::H264, nvenc, 22, 1920, 1080, 60.0, 30.0, 32.0),
            // Fuera a propósito: una animación muy simple a calidad 28 pesó
            // 5.7 MB, por debajo del rango (7.9 MB). Así de lejos puede caer.
            (Codec::Av1, cpu, 32, 1920, 1080, 60.0, 30.0, 11.7),
        ];
        for (codec, engine, q, w, h, fps, secs, real) in cases {
            let total =
                bytes(converted_kbps(codec, engine, q, w, h, fps), secs) + bytes(192.0, secs);
            let (low, high) = range(total);
            let real = (real * 1_000_000.0) as u64;
            assert!(
                low <= real && real <= high,
                "{codec:?} q{q} {w}×{h}: real {real}, rango {}",
                range_label(low, high)
            );
        }
    }

    #[test]
    fn labels_and_rates() {
        assert_eq!(range_label(7_000_000, 15_400_000), "7.0–15 MB");
        assert_eq!(range_label(1_100_000_000, 2_600_000_000), "1.1–2.6 GB");
        assert_eq!(bytes(192.0, 35.0), 840_000);
        assert!((fps("30000/1001").unwrap() - 29.97).abs() < 0.01);
        assert_eq!(fps("60"), Some(60.0));
        assert_eq!(fps("1/0"), None);
    }
}
