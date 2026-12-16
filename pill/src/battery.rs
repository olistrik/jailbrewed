//! Battery voltage from LIS3DH ADC2. See `HARDWARE.md`, "Battery voltage".

/// The stock firmware rejects a calibration if `1.4 + adc_cal * K` is outside 0.8..=1.6.
const K: f32 = 0.00078125; // V per LSB at the pin: 0.8 V over the 10-bit range

/// Used when NVS has no valid `adc_cal`: the value measured at the end of a charge on the
/// tested Pill (stored -91.884). Other Pills can differ by some LSB (2.34 mV each).
pub const DEFAULT_ADC_CAL: f32 = -91.9;

/// True if the stock firmware also accepts this calibration.
pub fn adc_cal_valid(adc_cal: f32) -> bool {
    let intercept = 1.4 + adc_cal * K;
    adc_cal.is_finite() && (0.8..=1.6).contains(&intercept)
}

/// Battery voltage in mV. `adc_cal` is the raw ADC2 value at 4.2 V. The factor 3 (a 1/3
/// divider) is inferred, not measured.
pub fn millivolts(raw: f32, adc_cal: f32) -> u16 {
    let mv = (1.4 + (adc_cal - raw) * K) * 3000.0;
    mv.clamp(0.0, u16::MAX as f32).round() as u16
}

/// Rough state of charge of a single LiPo cell at rest, in percent. Under load or while
/// charging the voltage differs, so the value is only an estimate.
pub fn percent(mv: u16) -> f32 {
    const CURVE: [(u16, f32); 11] = [
        (3300, 0.0),
        (3600, 5.0),
        (3700, 12.0),
        (3750, 25.0),
        (3800, 40.0),
        (3850, 52.0),
        (3900, 62.0),
        (3950, 70.0),
        (4000, 78.0),
        (4100, 90.0),
        (4200, 100.0),
    ];
    if mv <= CURVE[0].0 {
        return 0.0;
    }
    for w in CURVE.windows(2) {
        let ((v0, p0), (v1, p1)) = (w[0], w[1]);
        if mv <= v1 {
            return p0 + (p1 - p0) * (mv - v0) as f32 / (v1 - v0) as f32;
        }
    }
    100.0
}
