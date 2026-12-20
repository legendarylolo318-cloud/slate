use crate::cache::{CacheResult, CacheTier};
use crate::tidal_api::{
    AllFavoriteIds, PaginatedTracks, TidalAlbumDetail, TidalArtistDetail, TidalPlaylist,
    TidalTrack, TidalVideo,
};
use crate::AppState;
use crate::SlateError;

pub async fn get_user_playlists(
    state: &AppState,
    app_handle: crate::AppHandle,
    user_id: u64,
    offset: u32,
    limit: u32,
) -> Result<crate::tidal_api::PaginatedResponse<TidalPlaylist>, SlateError> {
    log::debug!(
        "[get_user_playlists]: user_id={}, offset={}, limit={}",
        user_id,
        offset,
        limit
    );

    let cache_key = format!("user-playlists:{}:{}:{}", user_id, offset, limit);
    match state
        .disk_cache
        .get(&cache_key, CacheTier::UserContent)
        .await
    {
        CacheResult::Fresh(bytes) => {
            if let Ok(data) = serde_json::from_slice(&bytes) {
                return Ok(data);
            }
        }
        CacheResult::Stale(bytes) => {
            if let Ok(data) =
                serde_json::from_slice::<crate::tidal_api::PaginatedResponse<TidalPlaylist>>(&bytes)
            {
                if state.disk_cache.mark_in_flight(&cache_key).await {
                    if state.disk_cache.should_retry_refresh(&cache_key, 300).await {
                        state.disk_cache.mark_refresh_attempt(&cache_key).await;
                        let handle = app_handle.clone();
                        let key = cache_key.clone();
                        tokio::spawn(async move {
                            let st = handle.state::<AppState>();
                            let result = crate::tidal_api::as_background(async {
                                let mut client = st.tidal_client.lock().await;
                                client.get_user_playlists(user_id, offset, limit).await
                            })
                            .await;
                            if let Ok(fresh) = result {
                                if let Ok(json) = serde_json::to_vec(&fresh) {
                                    st.disk_cache
                                        .put(
                                            &key,
                                            &json,
                                            CacheTier::UserContent,
                                            &["user-playlists", &format!("user:{}", user_id)],
                                        )
                                        .await
                                        .ok();
                                }
                            }
                            st.disk_cache.clear_in_flight(&key).await;
                        });
                    } else {
                        state.disk_cache.clear_in_flight(&cache_key).await;
                    }
                }
                return Ok(data);
            }
        }
        CacheResult::Miss => {}
    }

    let mut client = state.tidal_client.lock().await;
    let data = client.get_user_playlists(user_id, offset, limit).await?;
    drop(client);

    if let Ok(json) = serde_json::to_vec(&data) {
        state
            .disk_cache
            .put(
                &cache_key,
                &json,
                CacheTier::UserContent,
                &["user-playlists", &format!("user:{}", user_id)],
            )
            .await
            .ok();
    }
    Ok(data)
}

pub async fn get_all_playlists(
    state: &AppState,
    app_handle: crate::AppHandle,
    user_id: u64,
    offset: u32,
    limit: u32,
    order: String,
    order_direction: String,
) -> Result<crate::tidal_api::PaginatedResponse<TidalPlaylist>, SlateError> {
    log::debug!(
        "[get_all_playlists]: user_id={}, offset={}, limit={}",
        user_id,
        offset,
        limit
    );

    let cache_key = format!(
        "all-playlists:{}:{}:{}:{}:{}",
        user_id, offset, limit, order, order_direction
    );
    match state
        .disk_cache
        .get(&cache_key, CacheTier::UserContent)
        .await
    {
        CacheResult::Fresh(bytes) => {
            if let Ok(data) = serde_json::from_slice(&bytes) {
                return Ok(data);
            }
        }
        CacheResult::Stale(bytes) => {
            if let Ok(data) =
                serde_json::from_slice::<crate::tidal_api::PaginatedResponse<TidalPlaylist>>(&bytes)
            {
                if state.disk_cache.mark_in_flight(&cache_key).await {
                    if state.disk_cache.should_retry_refresh(&cache_key, 300).await {
                        state.disk_cache.mark_refresh_attempt(&cache_key).await;
                        let handle = app_handle.clone();
                        let key = cache_key.clone();
                        let o = order.clone();
                        let od = order_direction.clone();
                        tokio::spawn(async move {
                            let st = handle.state::<AppState>();
                            let result = crate::tidal_api::as_background(async {
                                let mut client = st.tidal_client.lock().await;
                                client
                                    .get_all_playlists(user_id, offset, limit, &o, &od)
                                    .await
                            })
                            .await;
                            if let Ok(fresh) = result {
                                if let Ok(json) = serde_json::to_vec(&fresh) {
                                    st.disk_cache
                                        .put(
                                            &key,
                                            &json,
                                            CacheTier::UserContent,
                                            &["all-playlists", &format!("user:{}", user_id)],
                                        )
                                        .await
                                        .ok();
                                }
                            }
                            st.disk_cache.clear_in_flight(&key).await;
                        });
                    } else {
                        state.disk_cache.clear_in_flight(&cache_key).await;
                    }
                }
                return Ok(data);
            }
        }
        CacheResult::Miss => {}
    }

    let data = {
        let mut client = state.tidal_client.lock().await;
        client
            .get_all_playlists(user_id, offset, limit, &order, &order_direction)
            .await?
    };

    if let Ok(json) = serde_json::to_vec(&data) {
        state
            .disk_cache
            .put(
                &cache_key,
                &json,
                CacheTier::UserContent,
                &["all-playlists", &format!("user:{}", user_id)],
            )
            .await
            .ok();
    }
    Ok(data)
}

pub async fn get_playlist_tracks(
    state: &AppState,
    app_handle: crate::AppHandle,
    playlist_id: String,
) -> Result<Vec<TidalTrack>, SlateError> {
    log::debug!("[get_playlist_tracks]: playlist_id={}", playlist_id);

    let cache_key = format!("playlist:{}", playlist_id);
    match state
        .disk_cache
        .get(&cache_key, CacheTier::UserContent)
        .await
    {
        CacheResult::Fresh(bytes) => {
            if let Ok(tracks) = serde_json::from_slice(&bytes) {
                return Ok(tracks);
            }
        }
        CacheResult::Stale(bytes) => {
            if let Ok(tracks) = serde_json::from_slice::<Vec<TidalTrack>>(&bytes) {
                if state.disk_cache.mark_in_flight(&cache_key).await {
                    // Only retry if last attempt was >5min ago (300s)
                    if state.disk_cache.should_retry_refresh(&cache_key, 300).await {
                        state.disk_cache.mark_refresh_attempt(&cache_key).await;
                        let handle = app_handle.clone();
                        let key = cache_key.clone();
                        let pid = playlist_id.clone();
                        tokio::spawn(async move {
                            let st = handle.state::<AppState>();
                            let result = crate::tidal_api::as_background(async {
                                let mut client = st.tidal_client.lock().await;
                                client.get_playlist_tracks(&pid).await
                            })
                            .await;
                            if let Ok(fresh) = result {
                                if let Ok(json) = serde_json::to_vec(&fresh) {
                                    st.disk_cache
                                        .put(
                                            &key,
                                            &json,
                                            CacheTier::UserContent,
                                            &["playlist", &format!("playlist:{}", pid)],
                                        )
                                        .await
                                        .ok();
                                }
                            }
                            st.disk_cache.clear_in_flight(&key).await;
                        });
                    } else {
                        state.disk_cache.clear_in_flight(&cache_key).await;
                    }
                }
                return Ok(tracks);
            }
        }
        CacheResult::Miss => {}
    }

    let mut client = state.tidal_client.lock().await;
    let tracks = client.get_playlist_tracks(&playlist_id).await?;
    drop(client);

    if let Ok(json) = serde_json::to_vec(&tracks) {
        state
            .disk_cache
            .put(
                &cache_key,
                &json,
                CacheTier::UserContent,
                &["playlist", &format!("playlist:{}", playlist_id)],
            )
            .await
            .ok();
    }
    Ok(tracks)
}

pub async fn get_playlist_tracks_page(
    state: &AppState,
    app_handle: crate::AppHandle,
    playlist_id: String,
    offset: u32,
    limit: u32,
    order: Option<String>,
    order_direction: Option<String>,
) -> Result<PaginatedTracks, SlateError> {
    log::debug!(
        "[get_playlist_tracks_page]: playlist_id={}, offset={}, limit={}",
        playlist_id,
        offset,
        limit
    );

    let cache_key = if order.is_some() && order_direction.is_some() {
        format!(
            "playlist-page:{}:{}:{}:{}:{}",
            playlist_id,
            offset,
            limit,
            order.as_deref().unwrap_or(""),
            order_direction.as_deref().unwrap_or("")
        )
    } else {
        format!("playlist-page:{}:{}:{}", playlist_id, offset, limit)
    };
    match state
        .disk_cache
        .get(&cache_key, CacheTier::UserContent)
        .await
    {
        CacheResult::Fresh(bytes) => {
            if let Ok(tracks) = serde_json::from_slice(&bytes) {
                return Ok(tracks);
            }
        }
        CacheResult::Stale(bytes) => {
            if let Ok(tracks) = serde_json::from_slice::<PaginatedTracks>(&bytes) {
                if state.disk_cache.mark_in_flight(&cache_key).await {
                    // Only retry if last attempt was >5min ago (300s)
                    if state.disk_cache.should_retry_refresh(&cache_key, 300).await {
                        state.disk_cache.mark_refresh_attempt(&cache_key).await;
                        let handle = app_handle.clone();
                        let key = cache_key.clone();
                        let pid = playlist_id.clone();
                        let ord = order.clone();
                        let ord_dir = order_direction.clone();
                        tokio::spawn(async move {
                            let st = handle.state::<AppState>();
                            let result = crate::tidal_api::as_background(async {
                                let mut client = st.tidal_client.lock().await;
                                client
                                    .get_playlist_tracks_page(
                                        &pid,
                                        offset,
                                        limit,
                                        ord.as_deref(),
                                        ord_dir.as_deref(),
                                    )
                                    .await
                            })
                            .await;
                            if let Ok(fresh) = result {
                                if let Ok(json) = serde_json::to_vec(&fresh) {
                                    st.disk_cache
                                        .put(
                                            &key,
                                            &json,
                                            CacheTier::UserContent,
                                            &["playlist", &format!("playlist:{}", pid)],
                                        )
                                        .await
                                        .ok();
                                }
                            }
                            st.disk_cache.clear_in_flight(&key).await;
                        });
                    } else {
                        state.disk_cache.clear_in_flight(&cache_key).await;
                    }
                }
                return Ok(tracks);
            }
        }
        CacheResult::Miss => {}
    }

    let mut client = state.tidal_client.lock().await;
    let tracks = client
        .get_playlist_tracks_page(
            &playlist_id,
            offset,
            limit,
            order.as_deref(),
            order_direction.as_deref(),
        )
        .await?;
    drop(client);

    if let Ok(json) = serde_json::to_vec(&tracks) {
        state
            .disk_cache
            .put(
                &cache_key,
                &json,
                CacheTier::UserContent,
                &["playlist", &format!("playlist:{}", playlist_id)],
            )
            .await
            .ok();
    }
    Ok(tracks)
}

pub async fn get_favorite_playlists(
    state: &AppState,
    app_handle: crate::AppHandle,
    user_id: u64,
    offset: u32,
    limit: u32,
) -> Result<crate::tidal_api::PaginatedResponse<TidalPlaylist>, SlateError> {
    log::debug!(
        "[get_favorite_playlists]: user_id={}, offset={}, limit={}",
        user_id,
        offset,
        limit
    );

    let cache_key = format!("fav-playlists:{}:{}:{}", user_id, offset, limit);
    match state
        .disk_cache
        .get(&cache_key, CacheTier::UserContent)
        .await
    {
        CacheResult::Fresh(bytes) => {
            if let Ok(data) = serde_json::from_slice(&bytes) {
                return Ok(data);
            }
        }
        CacheResult::Stale(bytes) => {
            if let Ok(data) =
                serde_json::from_slice::<crate::tidal_api::PaginatedResponse<TidalPlaylist>>(&bytes)
            {
                if state.disk_cache.mark_in_flight(&cache_key).await {
                    if state.disk_cache.should_retry_refresh(&cache_key, 300).await {
                        state.disk_cache.mark_refresh_attempt(&cache_key).await;
                        let handle = app_handle.clone();
                        let key = cache_key.clone();
                        tokio::spawn(async move {
                            let st = handle.state::<AppState>();
                            let result = crate::tidal_api::as_background(async {
                                let mut client = st.tidal_client.lock().await;
                                client.get_favorite_playlists(user_id, offset, limit).await
                            })
                            .await;
                            if let Ok(fresh) = result {
                                if let Ok(json) = serde_json::to_vec(&fresh) {
                                    st.disk_cache
                                        .put(
                                            &key,
                                            &json,
                                            CacheTier::UserContent,
                                            &["fav-playlists", &format!("user:{}", user_id)],
                                        )
                                        .await
                                        .ok();
                                }
                            }
                            st.disk_cache.clear_in_flight(&key).await;
                        });
                    } else {
                        state.disk_cache.clear_in_flight(&cache_key).await;
                    }
                }
                return Ok(data);
            }
        }
        CacheResult::Miss => {}
    }

    let mut client = state.tidal_client.lock().await;
    let data = client
        .get_favorite_playlists(user_id, offset, limit)
        .await?;
    drop(client);

    if let Ok(json) = serde_json::to_vec(&data) {
        state
            .disk_cache
            .put(
                &cache_key,
                &json,
                CacheTier::UserContent,
                &["fav-playlists", &format!("user:{}", user_id)],
            )
            .await
            .ok();
    }
    Ok(data)
}

pub async fn get_favorite_albums(
    state: &AppState,
    app_handle: crate::AppHandle,
    user_id: u64,
    offset: u32,
    limit: u32,
    order: String,
    order_direction: String,
) -> Result<crate::tidal_api::PaginatedResponse<TidalAlbumDetail>, SlateError> {
    log::debug!(
        "[get_favorite_albums]: user_id={}, offset={}, limit={}, order={}, dir={}",
        user_id,
        offset,
        limit,
        order,
        order_direction
    );

    let cache_key = format!(
        "fav-albums:{}:{}:{}:{}:{}",
        user_id, offset, limit, order, order_direction
    );
    match state
        .disk_cache
        .get(&cache_key, CacheTier::UserContent)
        .await
    {
        CacheResult::Fresh(bytes) => {
            if let Ok(data) = serde_json::from_slice(&bytes) {
                return Ok(data);
            }
        }
        CacheResult::Stale(bytes) => {
            if let Ok(data) = serde_json::from_slice::<
                crate::tidal_api::PaginatedResponse<TidalAlbumDetail>,
            >(&bytes)
            {
                if state.disk_cache.mark_in_flight(&cache_key).await {
                    if state.disk_cache.should_retry_refresh(&cache_key, 300).await {
                        state.disk_cache.mark_refresh_attempt(&cache_key).await;
                        let handle = app_handle.clone();
                        let key = cache_key.clone();
                        let order_bg = order.clone();
                        let dir_bg = order_direction.clone();
                        tokio::spawn(async move {
                            let st = handle.state::<AppState>();
                            let result = crate::tidal_api::as_background(async {
                                let mut client = st.tidal_client.lock().await;
                                client
                                    .get_favorite_albums(user_id, offset, limit, &order_bg, &dir_bg)
                                    .await
                            })
                            .await;
                            if let Ok(fresh) = result {
                                if let Ok(json) = serde_json::to_vec(&fresh) {
                                    st.disk_cache
                                        .put(
                                            &key,
                                            &json,
                                            CacheTier::UserContent,
                                            &["fav-albums", &format!("user:{}", user_id)],
                                        )
                                        .await
                                        .ok();
                                }
                            }
                            st.disk_cache.clear_in_flight(&key).await;
                        });
                    } else {
                        state.disk_cache.clear_in_flight(&cache_key).await;
                    }
                }
                return Ok(data);
            }
        }
        CacheResult::Miss => {}
    }

    let mut client = state.tidal_client.lock().await;
    let data = client
        .get_favorite_albums(user_id, offset, limit, &order, &order_direction)
        .await?;
    drop(client);

    if let Ok(json) = serde_json::to_vec(&data) {
        state
            .disk_cache
            .put(
                &cache_key,
                &json,
                CacheTier::UserContent,
                &["fav-albums", &format!("user:{}", user_id)],
            )
            .await
            .ok();
    }
    Ok(data)
}

pub async fn create_playlist(
    state: &AppState,
    title: String,
    description: String,
    access_type: String,
) -> Result<TidalPlaylist, SlateError> {
    log::debug!(
        "[create_playlist]: title={}, access_type={}",
        title,
        access_type
    );
    let client = state.tidal_client.lock().await;
    let playlist = client
        .create_playlist(&title, &description, &access_type)
        .await?;
    // Get user_id for cache invalidation before dropping the lock
    let user_id = client.tokens.as_ref().and_then(|t| t.user_id);
    drop(client);
    if let Some(uid) = user_id {
        state
            .disk_cache
            .invalidate_tag(&format!("user:{}", uid))
            .await;
    }
    state.disk_cache.invalidate_tag("folders").await;
    Ok(playlist)
}

pub async fn update_playlist(
    state: &AppState,
    playlist_id: String,
    title: String,
    description: String,
    access_type: String,
) -> Result<TidalPlaylist, SlateError> {
    log::debug!(
        "[update_playlist]: playlist_id={}, title={}",
        playlist_id,
        title
    );
    let client = state.tidal_client.lock().await;
    let playlist = client
        .update_playlist(&playlist_id, &title, &description, &access_type)
        .await?;
    let user_id = client.tokens.as_ref().and_then(|t| t.user_id);
    drop(client);
    if let Some(uid) = user_id {
        state
            .disk_cache
            .invalidate_tag(&format!("user:{}", uid))
            .await;
    }
    state.disk_cache.invalidate_tag("folders").await;
    Ok(playlist)
}

/// Drops a playlist's cached pages after a write to it. A write that failed may still have
/// reached the server, so they go either way.
pub(crate) async fn after_playlist_write<T>(
    cache: &crate::cache::DiskCache,
    playlist_id: &str,
    result: Result<T, SlateError>,
) -> Result<T, SlateError> {
    cache
        .invalidate_tag(&format!("playlist:{playlist_id}"))
        .await;
    result
}

pub async fn add_track_to_playlist(
    state: &AppState,
    playlist_id: String,
    track_id: u64,
) -> Result<(), SlateError> {
    log::debug!(
        "[add_track_to_playlist]: playlist_id={}, track_id={}",
        playlist_id,
        track_id
    );
    let client = state.tidal_client.lock().await;
    let result = client.add_track_to_playlist(&playlist_id, track_id).await;
    drop(client);
    after_playlist_write(&state.disk_cache, &playlist_id, result).await?;
    state.disk_cache.invalidate_tag("folders").await;
    Ok(())
}

/// "Add anyway": appends a copy of a track that is already in the playlist.
pub async fn add_track_to_playlist_anyway(
    state: &AppState,
    playlist_id: String,
    track_id: u64,
) -> Result<(), SlateError> {
    let client = state.tidal_client.lock().await;
    let result = client
        .add_track_to_playlist_with(&playlist_id, track_id, crate::tidal_api::OnDupes::Add)
        .await;
    drop(client);
    after_playlist_write(&state.disk_cache, &playlist_id, result).await?;
    state.disk_cache.invalidate_tag("folders").await;
    Ok(())
}

pub async fn remove_track_from_playlist(
    state: &AppState,
    playlist_id: String,
    index: u32,
) -> Result<(), SlateError> {
    log::debug!(
        "[remove_track_from_playlist]: playlist_id={}, index={}",
        playlist_id,
        index
    );
    let client = state.tidal_client.lock().await;
    let result = client.remove_track_from_playlist(&playlist_id, index).await;
    drop(client);
    after_playlist_write(&state.disk_cache, &playlist_id, result).await?;
    Ok(())
}

/// Moves playlist entry `from` to position `to`.
pub async fn move_playlist_item(
    state: &AppState,
    playlist_id: String,
    from: u32,
    to: u32,
) -> Result<(), SlateError> {
    log::debug!("[move_playlist_item]: playlist_id={playlist_id}, from={from}, to={to}");
    let client = state.tidal_client.lock().await;
    let result = client.move_playlist_item(&playlist_id, from, to).await;
    drop(client);
    after_playlist_write(&state.disk_cache, &playlist_id, result).await?;
    Ok(())
}

pub async fn delete_playlist(
    state: &AppState,
    user_id: u64,
    playlist_id: String,
) -> Result<(), SlateError> {
    log::debug!(
        "[delete_playlist]: user_id={}, playlist_id={}",
        user_id,
        playlist_id
    );
    let client = state.tidal_client.lock().await;
    let result = client.delete_playlist(&playlist_id).await;
    drop(client);
    after_playlist_write(&state.disk_cache, &playlist_id, result).await?;
    state
        .disk_cache
        .invalidate_tag(&format!("user:{}", user_id))
        .await;
    state.disk_cache.invalidate_tag("folders").await;
    Ok(())
}

pub async fn get_favorite_tracks(
    state: &AppState,
    app_handle: crate::AppHandle,
    user_id: u64,
    offset: u32,
    limit: u32,
    order: String,
    order_direction: String,
) -> Result<PaginatedTracks, SlateError> {
    log::debug!(
        "[get_favorite_tracks]: user_id={}, offset={}, limit={}",
        user_id,
        offset,
        limit
    );

    let cache_key = format!(
        "fav-tracks:{}:{}:{}:{}:{}",
        user_id, offset, limit, order, order_direction
    );
    match state
        .disk_cache
        .get(&cache_key, CacheTier::UserContent)
        .await
    {
        CacheResult::Fresh(bytes) => {
            if let Ok(tracks) = serde_json::from_slice(&bytes) {
                return Ok(tracks);
            }
        }
        CacheResult::Stale(bytes) => {
            if let Ok(tracks) = serde_json::from_slice::<PaginatedTracks>(&bytes) {
                if state.disk_cache.mark_in_flight(&cache_key).await {
                    // Only retry if last attempt was >5min ago (300s)
                    if state.disk_cache.should_retry_refresh(&cache_key, 300).await {
                        state.disk_cache.mark_refresh_attempt(&cache_key).await;
                        let handle = app_handle.clone();
                        let key = cache_key.clone();
                        let ord = order.clone();
                        let ord_dir = order_direction.clone();
                        tokio::spawn(async move {
                            let st = handle.state::<AppState>();
                            let result = crate::tidal_api::as_background(async {
                                let mut client = st.tidal_client.lock().await;
                                client
                                    .get_favorite_tracks(user_id, offset, limit, &ord, &ord_dir)
                                    .await
                            })
                            .await;
                            if let Ok(fresh) = result {
                                if let Ok(json) = serde_json::to_vec(&fresh) {
                                    st.disk_cache
                                        .put(
                                            &key,
                                            &json,
                                            CacheTier::UserContent,
                                            &["fav-tracks", &format!("user:{}", user_id)],
                                        )
                                        .await
                                        .ok();
                                }
                            }
                            st.disk_cache.clear_in_flight(&key).await;
                        });
                    } else {
                        state.disk_cache.clear_in_flight(&cache_key).await;
                    }
                }
                return Ok(tracks);
            }
        }
        CacheResult::Miss => {}
    }

    let mut client = state.tidal_client.lock().await;
    let tracks = client
        .get_favorite_tracks(user_id, offset, limit, &order, &order_direction)
        .await?;
    drop(client);

    if let Ok(json) = serde_json::to_vec(&tracks) {
        state
            .disk_cache
            .put(
                &cache_key,
                &json,
                CacheTier::UserContent,
                &["fav-tracks", &format!("user:{}", user_id)],
            )
            .await
            .ok();
    }
    Ok(tracks)
}

pub async fn get_favorite_track_ids(
    state: &AppState,
    user_id: u64,
) -> Result<Vec<u64>, SlateError> {
    log::debug!("[get_favorite_track_ids]");
    let client = state.tidal_client.lock().await;
    client.get_favorite_track_ids(user_id).await
}

pub async fn is_track_favorited(
    state: &AppState,
    user_id: u64,
    track_id: u64,
) -> Result<bool, SlateError> {
    log::debug!(
        "[is_track_favorited]: user_id={}, track_id={}",
        user_id,
        track_id
    );
    let client = state.tidal_client.lock().await;
    client.is_track_favorited(user_id, track_id).await
}

pub async fn add_favorite_track(
    state: &AppState,
    user_id: u64,
    track_id: u64,
) -> Result<(), SlateError> {
    log::debug!(
        "[add_favorite_track]: user_id={}, track_id={}",
        user_id,
        track_id
    );
    let client = state.tidal_client.lock().await;
    client.add_favorite_track(user_id, track_id).await?;
    drop(client);
    state.disk_cache.invalidate_tag("fav-tracks").await;
    Ok(())
}

pub async fn remove_favorite_track(
    state: &AppState,
    user_id: u64,
    track_id: u64,
) -> Result<(), SlateError> {
    log::debug!(
        "[remove_favorite_track]: user_id={}, track_id={}",
        user_id,
        track_id
    );
    let client = state.tidal_client.lock().await;
    client.remove_favorite_track(user_id, track_id).await?;
    drop(client);
    state.disk_cache.invalidate_tag("fav-tracks").await;
    Ok(())
}

pub async fn get_favorite_video_ids(
    state: &AppState,
    user_id: u64,
) -> Result<Vec<u64>, SlateError> {
    log::debug!("[get_favorite_video_ids]");
    let client = state.tidal_client.lock().await;
    client.get_favorite_video_ids(user_id).await
}

pub async fn get_favorite_videos(
    state: &AppState,
    user_id: u64,
    offset: u32,
    limit: u32,
) -> Result<Vec<TidalVideo>, SlateError> {
    log::debug!(
        "[get_favorite_videos]: user_id={}, offset={}, limit={}",
        user_id,
        offset,
        limit
    );
    let client = state.tidal_client.lock().await;
    client.get_favorite_videos(user_id, offset, limit).await
}

pub async fn add_favorite_video(
    state: &AppState,
    user_id: u64,
    video_id: u64,
) -> Result<(), SlateError> {
    log::debug!(
        "[add_favorite_video]: user_id={}, video_id={}",
        user_id,
        video_id
    );
    let client = state.tidal_client.lock().await;
    client.add_favorite_video(user_id, video_id).await
}

pub async fn remove_favorite_video(
    state: &AppState,
    user_id: u64,
    video_id: u64,
) -> Result<(), SlateError> {
    log::debug!(
        "[remove_favorite_video]: user_id={}, video_id={}",
        user_id,
        video_id
    );
    let client = state.tidal_client.lock().await;
    client.remove_favorite_video(user_id, video_id).await
}

pub async fn get_favorite_album_ids(
    state: &AppState,
    user_id: u64,
) -> Result<Vec<u64>, SlateError> {
    log::debug!("[get_favorite_album_ids]");
    let client = state.tidal_client.lock().await;
    client.get_favorite_album_ids(user_id).await
}

pub async fn is_album_favorited(
    state: &AppState,
    user_id: u64,
    album_id: u64,
) -> Result<bool, SlateError> {
    log::debug!(
        "[is_album_favorited]: user_id={}, album_id={}",
        user_id,
        album_id
    );
    let client = state.tidal_client.lock().await;
    client.is_album_favorited(user_id, album_id).await
}

pub async fn add_favorite_album(
    state: &AppState,
    user_id: u64,
    album_id: u64,
) -> Result<(), SlateError> {
    log::debug!(
        "[add_favorite_album]: user_id={}, album_id={}",
        user_id,
        album_id
    );
    let client = state.tidal_client.lock().await;
    client.add_favorite_album(user_id, album_id).await?;
    drop(client);
    state.disk_cache.invalidate_tag("fav-albums").await;
    Ok(())
}

pub async fn remove_favorite_album(
    state: &AppState,
    user_id: u64,
    album_id: u64,
) -> Result<(), SlateError> {
    log::debug!(
        "[remove_favorite_album]: user_id={}, album_id={}",
        user_id,
        album_id
    );
    let client = state.tidal_client.lock().await;
    client.remove_favorite_album(user_id, album_id).await?;
    drop(client);
    state.disk_cache.invalidate_tag("fav-albums").await;
    Ok(())
}

pub async fn get_favorite_playlist_uuids(
    state: &AppState,
    user_id: u64,
) -> Result<Vec<String>, SlateError> {
    log::debug!("[get_favorite_playlist_uuids]");
    let client = state.tidal_client.lock().await;
    client.get_favorite_playlist_uuids(user_id).await
}

pub async fn add_favorite_playlist(
    state: &AppState,
    user_id: u64,
    playlist_uuid: String,
) -> Result<(), SlateError> {
    log::debug!(
        "[add_favorite_playlist]: user_id={}, playlist_uuid={}",
        user_id,
        playlist_uuid
    );
    let client = state.tidal_client.lock().await;
    client
        .add_favorite_playlist(user_id, &playlist_uuid)
        .await?;
    drop(client);
    state.disk_cache.invalidate_tag("fav-playlists").await;
    Ok(())
}

pub async fn remove_favorite_playlist(
    state: &AppState,
    user_id: u64,
    playlist_uuid: String,
) -> Result<(), SlateError> {
    log::debug!(
        "[remove_favorite_playlist]: user_id={}, playlist_uuid={}",
        user_id,
        playlist_uuid
    );
    let client = state.tidal_client.lock().await;
    client
        .remove_favorite_playlist(user_id, &playlist_uuid)
        .await?;
    drop(client);
    state.disk_cache.invalidate_tag("fav-playlists").await;
    Ok(())
}

pub async fn get_favorite_artist_ids(
    state: &AppState,
    user_id: u64,
) -> Result<Vec<u64>, SlateError> {
    log::debug!("[get_favorite_artist_ids]");
    let client = state.tidal_client.lock().await;
    client.get_favorite_artist_ids(user_id).await
}

pub async fn add_favorite_artist(
    state: &AppState,
    user_id: u64,
    artist_id: u64,
) -> Result<(), SlateError> {
    log::debug!(
        "[add_favorite_artist]: user_id={}, artist_id={}",
        user_id,
        artist_id
    );
    let client = state.tidal_client.lock().await;
    client.add_favorite_artist(user_id, artist_id).await?;
    drop(client);
    state.disk_cache.invalidate_tag("fav-artists").await;
    Ok(())
}

pub async fn remove_favorite_artist(
    state: &AppState,
    user_id: u64,
    artist_id: u64,
) -> Result<(), SlateError> {
    log::debug!(
        "[remove_favorite_artist]: user_id={}, artist_id={}",
        user_id,
        artist_id
    );
    let client = state.tidal_client.lock().await;
    client.remove_favorite_artist(user_id, artist_id).await?;
    drop(client);
    state.disk_cache.invalidate_tag("fav-artists").await;
    Ok(())
}

pub async fn get_all_favorite_ids(
    state: &AppState,
    user_id: u64,
) -> Result<AllFavoriteIds, SlateError> {
    log::debug!("[get_all_favorite_ids]");
    let client = state.tidal_client.lock().await;
    client.get_all_favorite_ids(user_id).await
}

pub async fn add_favorite_mix(state: &AppState, mix_id: String) -> Result<(), SlateError> {
    log::debug!("[add_favorite_mix]: mix_id={}", mix_id);
    let client = state.tidal_client.lock().await;
    client.add_favorite_mix(&mix_id).await?;
    drop(client);
    state.disk_cache.invalidate_tag("fav-mixes").await;
    Ok(())
}

pub async fn remove_favorite_mix(state: &AppState, mix_id: String) -> Result<(), SlateError> {
    log::debug!("[remove_favorite_mix]: mix_id={}", mix_id);
    let client = state.tidal_client.lock().await;
    client.remove_favorite_mix(&mix_id).await?;
    drop(client);
    state.disk_cache.invalidate_tag("fav-mixes").await;
    Ok(())
}

pub async fn get_favorite_mix_ids(state: &AppState) -> Result<Vec<String>, SlateError> {
    log::debug!("[get_favorite_mix_ids]");
    let mut client = state.tidal_client.lock().await;
    client.get_favorite_mix_ids().await
}

pub async fn get_favorite_mixes(
    state: &AppState,
    app_handle: crate::AppHandle,
    offset: u32,
    limit: u32,
    order: String,
    order_direction: String,
) -> Result<crate::tidal_api::PaginatedResponse<crate::tidal_api::TidalFavoriteMix>, SlateError> {
    log::debug!(
        "[get_favorite_mixes]: offset={}, limit={}, order={}, dir={}",
        offset,
        limit,
        order,
        order_direction
    );

    let cache_key = format!(
        "fav-mixes:{}:{}:{}:{}",
        offset, limit, order, order_direction
    );
    match state
        .disk_cache
        .get(&cache_key, CacheTier::UserContent)
        .await
    {
        CacheResult::Fresh(bytes) => {
            if let Ok(data) = serde_json::from_slice(&bytes) {
                return Ok(data);
            }
        }
        CacheResult::Stale(bytes) => {
            if let Ok(data) = serde_json::from_slice::<
                crate::tidal_api::PaginatedResponse<crate::tidal_api::TidalFavoriteMix>,
            >(&bytes)
            {
                if state.disk_cache.mark_in_flight(&cache_key).await {
                    if state.disk_cache.should_retry_refresh(&cache_key, 300).await {
                        state.disk_cache.mark_refresh_attempt(&cache_key).await;
                        let handle = app_handle.clone();
                        let key = cache_key.clone();
                        let order_bg = order.clone();
                        let dir_bg = order_direction.clone();
                        tokio::spawn(async move {
                            let st = handle.state::<AppState>();
                            let result = crate::tidal_api::as_background(async {
                                let mut client = st.tidal_client.lock().await;
                                client
                                    .get_favorite_mixes(offset, limit, &order_bg, &dir_bg)
                                    .await
                            })
                            .await;
                            if let Ok(fresh) = result {
                                if let Ok(json) = serde_json::to_vec(&fresh) {
                                    st.disk_cache
                                        .put(&key, &json, CacheTier::UserContent, &["fav-mixes"])
                                        .await
                                        .ok();
                                }
                            }
                            st.disk_cache.clear_in_flight(&key).await;
                        });
                    } else {
                        state.disk_cache.clear_in_flight(&cache_key).await;
                    }
                }
                return Ok(data);
            }
        }
        CacheResult::Miss => {}
    }

    let mut client = state.tidal_client.lock().await;
    let data = client
        .get_favorite_mixes(offset, limit, &order, &order_direction)
        .await?;
    drop(client);

    if let Ok(json) = serde_json::to_vec(&data) {
        state
            .disk_cache
            .put(&cache_key, &json, CacheTier::UserContent, &["fav-mixes"])
            .await
            .ok();
    }
    Ok(data)
}

pub async fn add_tracks_to_playlist(
    state: &AppState,
    playlist_id: String,
    track_ids: Vec<u64>,
) -> Result<(), SlateError> {
    log::debug!(
        "[add_tracks_to_playlist]: playlist_id={}, count={}",
        playlist_id,
        track_ids.len()
    );
    let client = state.tidal_client.lock().await;
    client
        .add_tracks_to_playlist(&playlist_id, &track_ids)
        .await?;
    drop(client);
    state
        .disk_cache
        .invalidate_tag(&format!("playlist:{}", playlist_id))
        .await;
    state.disk_cache.invalidate_tag("folders").await;
    Ok(())
}

pub async fn get_favorite_artists(
    state: &AppState,
    app_handle: crate::AppHandle,
    user_id: u64,
    offset: u32,
    limit: u32,
    order: String,
    order_direction: String,
) -> Result<crate::tidal_api::PaginatedResponse<TidalArtistDetail>, SlateError> {
    log::debug!(
        "[get_favorite_artists]: user_id={}, offset={}, limit={}, order={}, dir={}",
        user_id,
        offset,
        limit,
        order,
        order_direction
    );

    let cache_key = format!(
        "fav-artists:{}:{}:{}:{}:{}",
        user_id, offset, limit, order, order_direction
    );
    match state
        .disk_cache
        .get(&cache_key, CacheTier::UserContent)
        .await
    {
        CacheResult::Fresh(bytes) => {
            if let Ok(data) = serde_json::from_slice(&bytes) {
                return Ok(data);
            }
        }
        CacheResult::Stale(bytes) => {
            if let Ok(data) = serde_json::from_slice::<
                crate::tidal_api::PaginatedResponse<TidalArtistDetail>,
            >(&bytes)
            {
                if state.disk_cache.mark_in_flight(&cache_key).await {
                    if state.disk_cache.should_retry_refresh(&cache_key, 300).await {
                        state.disk_cache.mark_refresh_attempt(&cache_key).await;
                        let handle = app_handle.clone();
                        let key = cache_key.clone();
                        let order_bg = order.clone();
                        let dir_bg = order_direction.clone();
                        tokio::spawn(async move {
                            let st = handle.state::<AppState>();
                            let result = crate::tidal_api::as_background(async {
                                let mut client = st.tidal_client.lock().await;
                                client
                                    .get_favorite_artists(
                                        user_id, offset, limit, &order_bg, &dir_bg,
                                    )
                                    .await
                            })
                            .await;
                            if let Ok(fresh) = result {
                                if let Ok(json) = serde_json::to_vec(&fresh) {
                                    st.disk_cache
                                        .put(
                                            &key,
                                            &json,
                                            CacheTier::UserContent,
                                            &["fav-artists", &format!("user:{}", user_id)],
                                        )
                                        .await
                                        .ok();
                                }
                            }
                            st.disk_cache.clear_in_flight(&key).await;
                        });
                    } else {
                        state.disk_cache.clear_in_flight(&cache_key).await;
                    }
                }
                return Ok(data);
            }
        }
        CacheResult::Miss => {}
    }

    let mut client = state.tidal_client.lock().await;
    let data = client
        .get_favorite_artists(user_id, offset, limit, &order, &order_direction)
        .await?;
    drop(client);

    if let Ok(json) = serde_json::to_vec(&data) {
        state
            .disk_cache
            .put(
                &cache_key,
                &json,
                CacheTier::UserContent,
                &["fav-artists", &format!("user:{}", user_id)],
            )
            .await
            .ok();
    }
    Ok(data)
}

pub async fn get_playlist_folders(
    state: &AppState,
    app_handle: crate::AppHandle,
    folder_id: String,
    include_only: Option<String>,
    offset: u32,
    limit: u32,
    order: String,
    order_direction: String,
    cursor: Option<String>,
) -> Result<serde_json::Value, SlateError> {
    log::debug!(
        "[get_playlist_folders]: folder_id={}, offset={}, limit={}, cursor={:?}",
        folder_id,
        offset,
        limit,
        cursor
    );

    let cache_key = format!(
        "playlist-folders:{}:{:?}:{}:{}:{}:{}:{:?}",
        folder_id, include_only, offset, limit, order, order_direction, cursor
    );

    match state
        .disk_cache
        .get(&cache_key, CacheTier::UserContent)
        .await
    {
        CacheResult::Fresh(bytes) => {
            if let Ok(val) = serde_json::from_slice(&bytes) {
                return Ok(val);
            }
        }
        CacheResult::Stale(bytes) => {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                if state.disk_cache.mark_in_flight(&cache_key).await {
                    if state.disk_cache.should_retry_refresh(&cache_key, 300).await {
                        state.disk_cache.mark_refresh_attempt(&cache_key).await;
                        let handle = app_handle.clone();
                        let key = cache_key.clone();
                        let fi = folder_id.clone();
                        let io = include_only.clone();
                        let o = order.clone();
                        let od = order_direction.clone();
                        let c = cursor.clone();
                        tokio::spawn(async move {
                            let st = handle.state::<AppState>();
                            let result = crate::tidal_api::as_background(async {
                                let mut client = st.tidal_client.lock().await;
                                client
                                    .get_playlist_folders(
                                        &fi,
                                        io.as_deref().unwrap_or(""),
                                        offset,
                                        limit,
                                        &o,
                                        &od,
                                        c.as_deref().unwrap_or(""),
                                    )
                                    .await
                            })
                            .await;
                            match result {
                                Ok(fresh) => {
                                    if let Ok(bytes) = serde_json::to_vec(&fresh) {
                                        st.disk_cache
                                            .put(
                                                &key,
                                                &bytes,
                                                CacheTier::UserContent,
                                                &["folders", &format!("folder:{}", fi)],
                                            )
                                            .await
                                            .ok();
                                    }
                                }
                                Err(e) => {
                                    log::warn!("[get_playlist_folders] bg refresh failed: {}", e);
                                }
                            }
                            st.disk_cache.clear_in_flight(&key).await;
                        });
                    } else {
                        state.disk_cache.clear_in_flight(&cache_key).await;
                    }
                }
                return Ok(val);
            }
        }
        CacheResult::Miss => {}
    }

    let data = {
        let mut client = state.tidal_client.lock().await;
        client
            .get_playlist_folders(
                &folder_id,
                include_only.as_deref().unwrap_or(""),
                offset,
                limit,
                &order,
                &order_direction,
                cursor.as_deref().unwrap_or(""),
            )
            .await?
    };

    if let Ok(bytes) = serde_json::to_vec(&data) {
        state
            .disk_cache
            .put(
                &cache_key,
                &bytes,
                CacheTier::UserContent,
                &["folders", &format!("folder:{}", folder_id)],
            )
            .await
            .ok();
    }

    Ok(data)
}

pub async fn get_all_flattened_playlists(
    state: &AppState,
) -> Result<Vec<serde_json::Value>, SlateError> {
    let mut client = state.tidal_client.lock().await;
    client.get_all_flattened_playlists().await
}

pub async fn create_playlist_folder(
    state: &AppState,
    folder_id: String,
    name: String,
    trns: String,
) -> Result<serde_json::Value, SlateError> {
    log::debug!(
        "[create_playlist_folder]: folder_id={}, name={}, trns={}",
        folder_id,
        name,
        trns
    );
    let result = {
        let client = state.tidal_client.lock().await;
        client
            .create_playlist_folder(&folder_id, &name, &trns)
            .await
    };
    state.disk_cache.invalidate_tag("folders").await;
    result
}

pub async fn rename_playlist_folder(
    state: &AppState,
    folder_trn: String,
    name: String,
) -> Result<(), SlateError> {
    log::debug!(
        "[rename_playlist_folder]: folder_trn={}, name={}",
        folder_trn,
        name
    );
    let result = {
        let client = state.tidal_client.lock().await;
        client.rename_playlist_folder(&folder_trn, &name).await
    };
    state.disk_cache.invalidate_tag("folders").await;
    result
}

pub async fn delete_playlist_folder(
    state: &AppState,
    folder_trn: String,
) -> Result<(), SlateError> {
    log::debug!("[delete_playlist_folder]: folder_trn={}", folder_trn);
    let result = {
        let client = state.tidal_client.lock().await;
        client.delete_playlist_folder(&folder_trn).await
    };
    state.disk_cache.invalidate_tag("folders").await;
    result
}

pub async fn move_playlist_to_folder(
    state: &AppState,
    folder_id: String,
    playlist_trn: String,
) -> Result<(), SlateError> {
    log::debug!(
        "[move_playlist_to_folder]: folder_id={}, playlist_trn={}",
        folder_id,
        playlist_trn
    );
    let result = {
        let client = state.tidal_client.lock().await;
        client
            .move_playlist_to_folder(&folder_id, &playlist_trn)
            .await
    };
    state.disk_cache.invalidate_tag("folders").await;
    result
}

pub async fn get_playlist_recommendations(
    state: &AppState,
    playlist_id: String,
    offset: u32,
    limit: u32,
) -> Result<PaginatedTracks, SlateError> {
    let mut client = state.tidal_client.lock().await;
    client
        .get_playlist_recommendations(&playlist_id, offset, limit)
        .await
}

/// One batch of suggested tracks for a playlist.
pub struct Suggestions {
    pub tracks: Vec<TidalTrack>,
    /// Where the next batch starts.
    pub next_offset: u32,
    /// TIDAL has no more to offer.
    pub exhausted: bool,
}

const SUGGEST_PAGE: u32 = 20;
const SUGGEST_TRIES: u32 = 4;

/// Up to `want` suggestions starting at `offset`, none of them already in the playlist. All
/// requests go through the paced client; stops after a few pages even if short.
pub async fn playlist_suggestions(
    state: &AppState,
    app_handle: crate::AppHandle,
    playlist_id: &str,
    offset: u32,
    want: usize,
) -> Result<Suggestions, SlateError> {
    let existing = crate::playlist_tools::keys_of(
        &get_playlist_tracks(state, app_handle, playlist_id.to_string()).await?,
    );
    let mut out: Vec<TidalTrack> = Vec::new();
    let mut next = offset;
    let mut exhausted = false;
    for _ in 0..SUGGEST_TRIES {
        let page = get_playlist_recommendations(state, playlist_id.to_string(), next, SUGGEST_PAGE)
            .await?;
        let got = page.items.len() as u32;
        next += got;
        let mut fresh = crate::playlist_tools::filter_suggestions(page.items, &existing);
        fresh.retain(|t| {
            !out.iter()
                .any(|o| crate::playlist_tools::track_key(o) == crate::playlist_tools::track_key(t))
        });
        out.extend(fresh);
        if got < SUGGEST_PAGE {
            exhausted = true;
            break;
        }
        if out.len() >= want {
            break;
        }
    }
    out.truncate(want);
    Ok(Suggestions {
        tracks: out,
        next_offset: next,
        exhausted,
    })
}

/// Tracks added per request when filling a playlist.
pub const ADD_BATCH: usize = 50;
const ADD_PAUSE: std::time::Duration = std::time::Duration::from_millis(300);
/// Pause between single-item edits (remove, move) of one bulk operation.
pub const EDIT_PAUSE: std::time::Duration = std::time::Duration::from_millis(250);

/// Adds `ids` to a playlist in batches with a pause between them (all requests go through the
/// paced client). A batch TIDAL rejects is retried one track at a time so the rest still land.
/// Returns how many were added; rate limiting stops with the error.
pub async fn add_tracks_paced(
    state: &AppState,
    playlist_id: &str,
    ids: &[u64],
) -> Result<usize, SlateError> {
    add_tracks_paced_until(state, playlist_id, ids, &|| false).await
}

/// [`add_tracks_paced`] that stops before the next batch once `stop` says so.
pub async fn add_tracks_paced_until(
    state: &AppState,
    playlist_id: &str,
    ids: &[u64],
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<usize, SlateError> {
    let mut added = 0usize;
    for (n, batch) in ids.chunks(ADD_BATCH).enumerate() {
        if n > 0 {
            tokio::time::sleep(ADD_PAUSE).await;
        }
        if stop() {
            break;
        }
        match add_tracks_to_playlist(state, playlist_id.to_string(), batch.to_vec()).await {
            Ok(()) => added += batch.len(),
            Err(e) if e.is_rate_limited() => return Err(e),
            Err(_) => {
                for id in batch {
                    tokio::time::sleep(ADD_PAUSE).await;
                    match add_tracks_to_playlist(state, playlist_id.to_string(), vec![*id]).await {
                        Ok(()) => added += 1,
                        Err(e) if e.is_rate_limited() => return Err(e),
                        Err(_) => {}
                    }
                }
            }
        }
    }
    Ok(added)
}

/// Waits before each retry of the first add to a playlist created a moment ago.
pub const NEW_PLAYLIST_RETRY: [std::time::Duration; 3] = [
    std::time::Duration::from_millis(400),
    std::time::Duration::from_millis(1200),
    std::time::Duration::from_millis(3000),
];

/// Adds `ids` to a playlist that was just created, riding out the short window in
/// which TIDAL's edit host does not know it yet (see
/// [`crate::tidal_api::TidalClient::add_tracks_to_new_playlist`]).
pub async fn add_tracks_to_new_playlist(
    state: &AppState,
    playlist_id: &str,
    ids: Vec<u64>,
) -> Result<(), SlateError> {
    // The client is locked per attempt, not across the waits: every other request
    // (the next track's stream URL among them) would otherwise queue behind them.
    let result = crate::tidal_api::retry_new_playlist(&NEW_PLAYLIST_RETRY, || async {
        let client = state.tidal_client.lock().await;
        client
            .add_tracks_to_new_playlist_once(playlist_id, &ids)
            .await
    })
    .await;
    state
        .disk_cache
        .invalidate_tag(&format!("playlist:{playlist_id}"))
        .await;
    state.disk_cache.invalidate_tag("folders").await;
    result
}

/// A new playlist (`access_type` "UNLISTED" or "PUBLIC") holding `ids`, repeats removed.
pub async fn create_playlist_with_tracks(
    state: &AppState,
    title: String,
    access_type: &str,
    ids: &[u64],
) -> Result<(TidalPlaylist, usize), SlateError> {
    create_playlist_with_tracks_until(state, title, access_type, ids, &|| false).await
}

/// [`create_playlist_with_tracks`] whose adding stops once `stop` says so.
///
/// Once the playlist exists this never returns `Err`: a failure while filling it
/// (rate limit, a refused batch) ends the adding and the count of tracks that did
/// land is returned, so the caller can say "saved with N of M" instead of
/// reporting a playlist that is in the library as "could not create".
pub async fn create_playlist_with_tracks_until(
    state: &AppState,
    title: String,
    access_type: &str,
    ids: &[u64],
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<(TidalPlaylist, usize), SlateError> {
    let ids = crate::playlist_tools::unique_ids(ids);
    let playlist = create_playlist(state, title, String::new(), access_type.into()).await?;
    let Some(first) = ids.chunks(ADD_BATCH).next() else {
        return Ok((playlist, 0));
    };
    let mut added = 0usize;
    match add_tracks_to_new_playlist(state, &playlist.uuid, first.to_vec()).await {
        Ok(()) => added += first.len(),
        Err(e) => {
            log::warn!(
                "new playlist {}: first add failed: {}",
                playlist.uuid,
                e.log_safe()
            );
            // A batch with one unavailable track fails whole: go one by one.
            for id in first {
                if stop() {
                    break;
                }
                tokio::time::sleep(ADD_PAUSE).await;
                match add_tracks_to_playlist(state, playlist.uuid.clone(), vec![*id]).await {
                    Ok(()) => added += 1,
                    Err(e) if e.is_rate_limited() => return Ok((playlist, added)),
                    Err(_) => {}
                }
            }
        }
    }
    if ids.len() > first.len() && !stop() {
        tokio::time::sleep(ADD_PAUSE).await;
        match add_tracks_paced_until(state, &playlist.uuid, &ids[first.len()..], stop).await {
            Ok(n) => added += n,
            Err(e) => log::warn!(
                "new playlist {}: adding stopped: {}",
                playlist.uuid,
                e.log_safe()
            ),
        }
    }
    Ok((playlist, added))
}
