// SPDX-License-Identifier: GPL-3.0-only
//! Offline release verification. Does not launch the engine or run models.
use bulbul_engine_core::{components::Components, engine::{verify_manifest, EngineManifest}, menu::Menu};
use std::{env, fs};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let public = include_str!("../engine.pub");
    for file in env::args().skip(1) {
        let bytes = fs::read(&file)?;
        let signature = fs::read_to_string(format!("{file}.sig"))?;
        verify_manifest(&bytes, &signature, public)?;
        if file.ends_with("engine-manifest.json") {
            let manifest = EngineManifest::parse(&bytes)?;
            if manifest.protocol != bulbul_engine_protocol::PROTOCOL_VERSION || manifest.assets.len() != 6 {
                return Err("unexpected engine protocol or missing targets".into());
            }
        } else if file.ends_with("components.json") {
            Components::from_json(std::str::from_utf8(&bytes)?)?;
        } else if file.ends_with("menu.json") {
            Menu::from_json(std::str::from_utf8(&bytes)?)?;
        }
        println!("Verified {file}");
    }
    Ok(())
}
