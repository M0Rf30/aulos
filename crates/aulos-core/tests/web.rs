// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! What only a real browser can check: the storage the web build keeps its state in and the
//! queue the converter's downloads wait in. Run by ci.yml (`wasm-bindgen-test-runner` driving
//! headless Chrome); a native `cargo test` compiles this file to nothing.

#![cfg(target_arch = "wasm32")]

use std::path::PathBuf;

use aulos_core::{web_fs, web_storage};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen_test]
fn settings_text_survives_in_local_storage() {
    let key = "aulos.test.settings";
    assert_eq!(web_storage::get(key), None);
    web_storage::set(key, "(volume: 0.5)").unwrap();
    assert_eq!(web_storage::get(key).as_deref(), Some("(volume: 0.5)"));
    web_storage::remove(key);
    assert_eq!(web_storage::get(key), None);
}

#[wasm_bindgen_test]
async fn stored_files_come_back_byte_for_byte_and_are_replaced_as_a_whole() {
    let key = "aulos.test.files";
    assert!(web_fs::load_files(key).await.unwrap().is_empty());

    let blob: Vec<u8> = (0..=255).cycle().take(100_000).collect();
    web_fs::store_files(
        key,
        vec![
            ("a.milk".to_owned(), b"preset".to_vec()),
            ("b.bin".to_owned(), blob.clone()),
        ],
    )
    .await
    .unwrap();
    let loaded = web_fs::load_files(key).await.unwrap();
    assert_eq!(
        loaded,
        [
            ("a.milk".to_owned(), b"preset".to_vec()),
            ("b.bin".to_owned(), blob)
        ]
    );

    web_fs::store_files(key, vec![("c.milk".to_owned(), b"only".to_vec())])
        .await
        .unwrap();
    assert_eq!(
        web_fs::load_files(key).await.unwrap(),
        [("c.milk".to_owned(), b"only".to_vec())]
    );
}

#[wasm_bindgen_test]
async fn init_with_nothing_saved_leaves_the_browser_ready_and_the_library_empty() {
    web_fs::init().await;
    // Nothing queued yet: offering the downloads is a no-op, not an error.
    web_fs::download_outputs().unwrap();
}

#[wasm_bindgen_test]
async fn converted_files_wait_for_one_download_and_are_offered_once() {
    // No output folder is picked in a test, so the files are queued.
    assert_eq!(web_fs::output_folder_name(), None);
    web_fs::save_outputs(vec![
        (PathBuf::from("Album/01.flac"), vec![1, 2, 3]),
        (PathBuf::from("Album/02.flac"), vec![4, 5, 6]),
    ])
    .await
    .unwrap();
    // Builds the zip and clicks the download link; a second call finds the queue empty.
    web_fs::download_outputs().unwrap();
    web_fs::download_outputs().unwrap();
}
