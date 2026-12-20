use meshcatalog_core::{contracts::*, error::IpcError};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

fn assert_wire<T: DeserializeOwned + Serialize>(wire: Value) {
    let dto: T = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(dto).unwrap(), wire);
}

#[test]
fn search_contract_preserves_distinct_path_names_and_untagged_items() {
    assert_wire::<SearchQuery>(json!({
        "text": ".stl", "viewMode": "models", "sourceFilter": "local", "folderId": null,
        "facets": {}, "limit": 20, "offset": 0
    }));
    assert_wire::<SearchItemDto>(json!({
        "id": 2, "sourceId": 1, "sourceKind": "local_dir", "folderId": null, "containerKind": "zip_archive",
        "canonicalUri": "local://D:/Pack.zip", "displayTitle": "Pack", "rawName": "Pack.zip",
        "relativePath": "Pack.zip", "primaryExt": "zip", "hasCloudPlaceholder": false,
        "fileCount": 2, "totalBytes": 100, "updatedAt": 1000,
        "heroThumbnail": {"id": 42, "origin": "3mf_plate", "frameCount": 1, "width": 256, "height": 256},
        "tags": []
    }));
    assert_wire::<SearchResultPage>(json!({
        "totalModels": 1, "totalFiles": 2, "subfolders": [],
        "items": [{"id": 4, "modelId": 2, "sourceId": 1, "folderId": null, "parentArchiveId": 3,
                   "parentArchiveName": "Pack.zip", "uri": "zip://local://D:/Pack.zip#part.stl",
                   "relPath": "Pack.zip/part.stl", "filename": "part.stl", "ext": "stl",
                   "storageState": "zip_entry", "sizeBytes": 30, "mtimeUnix": null,
                   "thumbnail": null, "geometry": {"triangleCount": 4, "bboxXMm": 2.0, "bboxYMm": 4.0, "bboxZMm": 8.0}}],
        "facetCounts": {"format": [{"slug": "stl", "labelIt": "STL", "count": 1}]}, "queryTimeMs": 0.25
    }));
}

#[test]
fn search_affinity_wire_is_additive_and_keeps_direct_fields() {
    let direct = json!({
        "totalModels": 0, "totalFiles": 0, "subfolders": [], "items": [],
        "facetCounts": {"theme": []}, "queryTimeMs": 0.1
    });
    assert_wire::<SearchResultPage>(direct.clone());
    let mut offered = direct.clone();
    offered["canRequestAffinity"] = json!(true);
    assert_wire::<SearchResultPage>(offered.clone());
    offered["affinity"] = json!({"total": 0, "items": []});
    assert_wire::<SearchResultPage>(offered.clone());
    for item in [
        json!({"id": 4, "modelId": null, "sourceId": 1, "folderId": null, "uri": "local://D:/Wall.png",
            "relPath": "Wall.png", "filename": "Wall.png", "ext": "png", "storageState": "local_resident",
            "sizeBytes": 30, "mtimeUnix": null, "thumbnail": null, "geometry": null,
            "parentArchiveId": null, "parentArchiveName": null}),
        json!({"id": 2, "sourceId": 1, "sourceKind": "local_dir", "folderId": null,
            "containerKind": "folder_pack", "canonicalUri": "local://D:/Pack", "displayTitle": "Pack",
            "rawName": "Pack", "relativePath": "Pack", "primaryExt": "stl", "hasCloudPlaceholder": false,
            "fileCount": 2, "totalBytes": 60, "updatedAt": 0, "heroThumbnail": null, "tags": []}),
    ] {
        offered["affinity"] = json!({"total": 1, "items": [item]});
        assert_wire::<SearchResultPage>(offered.clone());
    }
    let error = serde_json::to_value(IpcError::ModelNotFound).unwrap();
    assert!(serde_json::from_value::<SearchResultPage>(error).is_err());
}

#[test]
fn m3_taxonomy_and_smart_folder_contracts_round_trip() {
    for key in [
        "print_tech",
        "category",
        "theme",
        "support_state",
        "scale",
        "creator",
    ] {
        assert_wire::<FacetKey>(json!(key));
    }
    assert!(serde_json::from_value::<FacetKey>(json!("custom")).is_err());
    for action in ["add", "exclude"] {
        assert_wire::<TagOverrideAction>(json!(action));
    }
    assert!(serde_json::from_value::<TagOverrideAction>(json!("remove")).is_err());
    for origin in ["local", "cloud", "mixed"] {
        assert_wire::<FolderOriginKind>(json!(origin));
    }
    assert_wire::<TaxonomyTagDto>(json!({
        "id": 9, "facet": "print_tech", "slug": "resin", "labelIt": "Resina", "labelEn": "Resin"
    }));
    let tag = json!({
        "facet": "print_tech", "slug": "resin", "labelIt": "Resina", "labelEn": "Resin",
        "origin": "auto", "confidence": 0.55, "motivationIt": "Ereditato da cartella 'Resina'"
    });
    assert_wire::<ModelTagDto>(tag.clone());
    assert_wire::<ModelTagDto>(json!({
        "facet": "category", "slug": "miniature", "labelIt": "Miniatura", "labelEn": "Miniature",
        "origin": "user_override", "confidence": 1.0, "motivationIt": "Aggiunto manualmente dall'utente"
    }));
    let thumb =
        json!({"id": 42, "origin": "3mf_plate", "frameCount": 1, "width": 256, "height": 256});
    assert_wire::<FolderCardDto>(json!({
        "id": 7, "sourceId": 1, "relPath": "Pack", "name": "Pack", "recursiveModelCount": 2,
        "recursiveFileCount": 4, "nestedFolderCount": 0, "sampleTitles": ["Pack"], "hasCloudPlaceholder": true,
        "heroThumbnail": thumb, "mosaicThumbnails": [{"id": 43, "origin": "wgpu_render", "frameCount": 4, "width": 1024, "height": 256}],
        "scrubItems": [{"modelId": 2, "displayTitle": "Pack", "thumbnail": thumb}],
        "resinModelCount": 1, "fdmModelCount": 1, "originKind": "mixed"
    }));
    let mut detail = json!({
        "id": 2, "sourceId": 1, "sourceKind": "local_dir", "sourceName": "Test", "containerKind": "zip_archive",
        "canonicalUri": "local://D:/Pack.zip", "displayTitle": "Pack", "rawName": "Pack.zip",
        "primaryExt": "zip", "hasCloudPlaceholder": false, "fileCount": 2, "totalBytes": 100,
        "updatedAt": 1000, "heroThumbnail": thumb, "files": [], "tags": [tag]
    });
    assert_wire::<ModelDetailDto>(detail.clone());
    detail["sourceKind"] = json!("dropbox");
    assert_wire::<ModelDetailDto>(detail.clone());
    detail.as_object_mut().unwrap().remove("tags");
    detail.as_object_mut().unwrap().remove("sourceKind");
    let decoded: ModelDetailDto = serde_json::from_value(detail).unwrap();
    assert_eq!(decoded.source_kind, SourceKind::LocalDir);
    assert!(decoded.tags.is_empty());

    let mut old_model_card = json!({
        "id": 2, "sourceId": 1, "folderId": null, "containerKind": "zip_archive",
        "canonicalUri": "local://D:/Pack.zip", "displayTitle": "Pack", "rawName": "Pack.zip",
        "relativePath": "Pack.zip", "primaryExt": "zip", "hasCloudPlaceholder": false,
        "fileCount": 2, "totalBytes": 100, "updatedAt": 1000, "heroThumbnail": null
    });
    let decoded: ModelCardDto = serde_json::from_value(old_model_card.clone()).unwrap();
    assert_eq!(decoded.source_kind, SourceKind::LocalDir);
    assert!(decoded.tags.is_empty());
    old_model_card["sourceKind"] = json!("dropbox");
    old_model_card["tags"] = json!([]);
    assert_wire::<SearchItemDto>(old_model_card);
}

#[test]
fn m4_dropbox_and_settings_contracts_round_trip() {
    assert_wire::<DropboxConnectResultDto>(json!({"accountEmail": "user@example.test"}));
    assert_wire::<DropboxAccountStatusDto>(
        json!({"connected": false, "accountId": null, "accountEmail": null, "needsReauth": false}),
    );
    assert_wire::<DropboxAccountStatusDto>(
        json!({"connected": true, "accountId": "dbid:test", "accountEmail": "user@example.test", "needsReauth": false}),
    );
    assert_wire::<DropboxRemoteFolderDto>(
        json!({"name": "FoO", "pathDisplay": "/FoO", "pathNormalized": "/foo"}),
    );
    assert_wire::<IndexerSettingsDto>(json!({"renderCloudStlInRam": false}));
}

#[test]
fn search_requires_the_nullable_folder_id() {
    let missing_folder = json!({
        "text": "", "viewMode": "files", "sourceFilter": "all",
        "facets": {}, "limit": 20, "offset": 0
    });
    assert!(serde_json::from_value::<SearchQuery>(missing_folder).is_err());
}

#[test]
fn status_and_events_use_numeric_passes_and_omit_optional_paths() {
    assert_wire::<ScanStatusDto>(json!({
        "isRunning": true, "isPaused": true, "activeSourceId": 1, "pass": 3, "phaseLabel": "Geometry",
        "processed": 0, "total": 2, "currentItem": null, "lastNoticeId": 9,
        "recentErrors": [{ "sourceId": 1, "message": "Unreadable archive", "recoverable": true, "noticeId": 9 }]
    }));
    assert_wire::<IndexerErrorEvent>(
        json!({"sourceId": 1, "message": "Legacy", "recoverable": true}),
    );
    let legacy: ScanStatusDto = serde_json::from_value(json!({
        "isRunning": false, "processed": 0, "total": 0, "recentErrors": []
    }))
    .unwrap();
    assert_eq!(legacy.last_notice_id, 0);
    assert_wire::<IndexerProgressEvent>(json!({
        "sourceId": 1, "pass": 3, "phaseLabel": "Geometry", "processed": 1, "total": 2, "currentItem": "Pack"
    }));
    assert_wire::<IndexerProgressEvent>(json!({
        "sourceId": 1, "pass": 3, "phaseLabel": "Geometry", "processed": 1, "total": 2, "currentItem": "Pack", "isPaused": true
    }));
    assert!(serde_json::from_value::<IndexerPass>(json!(0)).is_err());
    assert_wire::<IndexerBatchUpdatedEvent>(
        json!({"sourceId": 1, "updatedFolderIds": [2], "updatedModelIds": [3]}),
    );
    assert_wire::<IndexerCompletedEvent>(json!({
        "sourceId": null, "cancelled": false, "durationMs": 42, "modelsIndexed": 2, "filesIndexed": 3, "errorsCount": 0
    }));
}

#[test]
fn preview_metadata_is_additive_on_the_wire() {
    assert_wire::<ThumbnailDto>(
        json!({"id":42,"origin":"wgpu_render","frameCount":4,"width":1024,"height":256,"preferredFrame":2}),
    );
    assert_wire::<IndexerBatchUpdatedEvent>(
        json!({"sourceId":1,"updatedFolderIds":[],"updatedModelIds":[],"previewOnly":true}),
    );
    let event: IndexerBatchUpdatedEvent = serde_json::from_value(
        json!({"sourceId":1,"updatedFolderIds":[],"updatedModelIds":[],"previewOnly":false}),
    )
    .unwrap();
    assert!(serde_json::to_value(event)
        .unwrap()
        .get("previewOnly")
        .is_none());
}

#[test]
fn preview_metadata_is_projected_consistently_without_cache_io() {
    let dir = tempfile::tempdir().unwrap();
    let db = meshcatalog_core::db::Database::open(&dir.path().join("catalog.db")).unwrap();
    db.with_writer(|c| c.execute_batch(r#"
        INSERT INTO sources (id,kind,name,root_uri,created_at) VALUES (1,'local_dir','Test','local://test',0);
        INSERT INTO folders(id,source_id,rel_path,name,hero_thumb_id,preview_json,scrub_json) VALUES
          (7,1,'pack','Pack',42,'[43,44,45,46,47,48,49]','[{"modelId":11,"displayTitle":"Pack","thumbId":42},{"modelId":12,"displayTitle":"Other","thumbId":43}]');
        INSERT INTO thumbnails VALUES (42,'first','no-cache.webp','wgpu_render',4,1024,256,0),
          (43,'invalid','invalid.webp','creator_image',1,256,256,0),
          (44,'unavailable','unavailable.webp','creator_image',1,256,256,0),
          (45,'stale','stale.webp','wgpu_render',4,1024,256,0),
          (46,'mismatch','mismatch.webp','wgpu_render',4,256,256,0),
          (47,'legacy','legacy.webp','creator_image',1,256,256,0),
          (48,'more','more.webp','creator_image',1,256,256,0),
          (49,'single','single.webp','creator_image',1,256,256,0);
        INSERT INTO models(id,source_id,folder_id,container_kind,canonical_uri,display_title,raw_name,updated_at,hero_thumb_id)
          VALUES (11,1,7,'folder_pack','local://test/pack','Pack','Pack',0,42);
        INSERT INTO files(id,model_id,source_id,folder_id,uri,rel_path,filename,ext,storage_state,size_bytes,thumb_id)
          VALUES (21,11,1,7,'local://test/pack/a.stl','a.stl','a.stl','stl','local_resident',1,42),
                 (22,11,1,7,'local://test/pack/b.png','b.png','b.png','png','local_resident',1,43),
                 (23,11,1,7,'local://test/pack/c.png','c.png','c.png','png','local_resident',1,NULL),
                 (24,11,1,7,'local://test/pack/d.png','d.png','d.png','png','local_resident',1,49);
        INSERT INTO model_tags(model_id,tag_id,origin,confidence)
          SELECT 11,id,'auto',0.85 FROM tags WHERE facet='theme' AND slug='fantasy';
        INSERT INTO thumbnail_analysis VALUES (42,1,'valid',2,90),(43,1,'invalid',NULL,NULL),
          (44,1,'unavailable',NULL,NULL),(45,99,'valid',3,90),(46,1,'valid',1,90),(49,1,'valid',3,90);
    "#).map_err(Into::into)).unwrap();
    let query: SearchQuery = serde_json::from_value(json!({"text":"","viewMode":"models","sourceFilter":"all","folderId":null,"facets":{},"limit":20,"offset":0})).unwrap();
    let folders = serde_json::to_value(db.search_catalog(&query).unwrap()).unwrap();
    let query = SearchQuery {
        folder_id: Some(7),
        ..query
    };
    let page = serde_json::to_value(db.search_catalog(&query).unwrap()).unwrap();
    let detail = serde_json::to_value(db.get_model_detail(11).unwrap()).unwrap();
    let expected = json!({"id":42,"origin":"wgpu_render","frameCount":4,"width":1024,"height":256,"preferredFrame":2});
    assert_eq!(page["items"][0]["heroThumbnail"], expected);
    assert_eq!(detail["heroThumbnail"], expected);
    assert_eq!(detail["files"][0]["thumbnail"], expected);
    assert!(detail["files"][1]["thumbnail"].is_null());
    assert!(detail["files"][2]["thumbnail"].is_null());
    assert!(detail["files"][3]["thumbnail"]
        .get("preferredFrame")
        .is_none());
    let folder = &folders["subfolders"][0];
    assert_eq!(folder["heroThumbnail"], expected);
    assert_eq!(folder["scrubItems"][0]["thumbnail"], expected);
    assert_eq!(folder["scrubItems"].as_array().unwrap().len(), 1);
    let mosaic = folder["mosaicThumbnails"].as_array().unwrap();
    assert_eq!(
        mosaic
            .iter()
            .map(|t| t["id"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [45, 47, 48]
    );
    assert!(mosaic.iter().all(|t| t.get("preferredFrame").is_none()));
    let affinity = serde_json::to_value(
        db.search_catalog_with_affinity(
            &SearchQuery {
                text: "drago".into(),
                ..query.clone()
            },
            true,
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(affinity["affinity"]["items"][0]["heroThumbnail"], expected);
    let file_page = serde_json::to_value(
        db.search_catalog(&SearchQuery {
            view_mode: ViewMode::Files,
            ..query
        })
        .unwrap(),
    )
    .unwrap();
    let own = |id| {
        file_page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == id)
            .unwrap()["thumbnail"]
            .clone()
    };
    assert_eq!(own(21), expected);
    assert_eq!(own(22), Value::Null);
    assert_eq!(own(23), Value::Null);
}

#[test]
fn errors_expose_stable_codes_without_leaking_database_errors() {
    let examples = [
        (IpcError::SourceNotFound, "SOURCE_NOT_FOUND"),
        (IpcError::SourceUnavailable, "SOURCE_UNAVAILABLE"),
        (IpcError::SourceOverlap, "SOURCE_OVERLAP"),
        (IpcError::InvalidPath, "INVALID_PATH"),
        (IpcError::ScanAlreadyRunning, "SCAN_ALREADY_RUNNING"),
        (IpcError::ModelNotFound, "MODEL_NOT_FOUND"),
        (
            IpcError::from(rusqlite::Error::InvalidPath("private-dir".into())),
            "DATABASE_ERROR",
        ),
        (IpcError::InternalError, "INTERNAL_ERROR"),
        (IpcError::FileNotFound, "FILE_NOT_FOUND"),
        (
            IpcError::CloudPlaceholderBlocked,
            "CLOUD_PLACEHOLDER_BLOCKED",
        ),
        (
            IpcError::UnsupportedViewerFormat,
            "UNSUPPORTED_VIEWER_FORMAT",
        ),
        (IpcError::MeshTooLargeBlocked, "MESH_TOO_LARGE_BLOCKED"),
        (IpcError::CorruptMeshOrAsset, "CORRUPT_MESH_OR_ASSET"),
        (IpcError::InvalidTag, "INVALID_TAG"),
        (IpcError::DropboxAuthRequired, "DROPBOX_AUTH_REQUIRED"),
        (IpcError::DropboxAuthFailed, "DROPBOX_AUTH_FAILED"),
        (IpcError::DropboxRateLimited, "DROPBOX_RATE_LIMITED"),
        (IpcError::DropboxNetworkError, "DROPBOX_NETWORK_ERROR"),
        (IpcError::RemoteRangeUnsupported, "REMOTE_RANGE_UNSUPPORTED"),
    ];
    for (error, code) in examples {
        let wire = serde_json::to_value(error).unwrap();
        assert_eq!(wire["code"], code);
        assert!(!wire["message"].as_str().unwrap().is_empty());
        assert!(!wire.to_string().contains("private-dir"));
        assert!(wire.get("details").is_none());
    }
}

#[test]
fn confirmation_exposes_only_structured_details() {
    for details in [
        r#"{"sizeBytes":142000000,"triangleCount":15000001,"reason":"large_size"}"#,
        r#"{"sizeBytes":1073741825,"triangleCount":null,"reason":"large_size"}"#,
        r#"{"sizeBytes":142000000,"reason":"remote_fetch"}"#,
    ] {
        let wire =
            serde_json::to_value(IpcError::ConfirmationRequired(details.to_string())).unwrap();
        assert_eq!(wire["code"], "CONFIRMATION_REQUIRED");
        assert_eq!(wire["details"], details);
    }
}
