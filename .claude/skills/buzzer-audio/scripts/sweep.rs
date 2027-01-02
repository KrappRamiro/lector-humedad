    // A long marker at 2048 Hz, then 40 semitones from E5 (659 Hz) to G8 (6271 Hz), for response.py.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss, reason = "a throwaway test")]
    {
        use esp_idf_svc::hal::delay::FreeRtos;
        use fak_core::{melody::Tunable, morse::Beeper};
        FreeRtos::delay_ms(2500);
        for semitone in -1_i32..40 {
            let hertz = if semitone < 0 { 2048.0 } else { 659.26 * 2_f32.powf(semitone as f32 / 12.0) };
            drop(buzzer.set_tone(hertz as u32));
            drop(buzzer.set(true));
            FreeRtos::delay_ms(if semitone < 0 { 400 } else { 120 });
            drop(buzzer.set(false));
            FreeRtos::delay_ms(60);
        }
        drop(buzzer.reset_tone());
    }
