-- The schema and migration ledger v0.2.0-rc.1 leaves behind. Generated: see
-- "The stored release" in beam-migration/README.md. Never edited by hand.

CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;

COMMENT ON EXTENSION pg_trgm IS 'text similarity measurement and index searching based on trigrams';

CREATE TYPE admin_log_category AS ENUM (
    'library_scan',
    'system',
    'auth',
    'enrichment'
);

CREATE TYPE admin_log_level AS ENUM (
    'info',
    'warning',
    'error'
);

CREATE TYPE enrichment_status AS ENUM (
    'pending',
    'enriched',
    'unmatched',
    'failed'
);

CREATE TYPE file_status AS ENUM (
    'known',
    'changed',
    'unknown'
);

CREATE TYPE stream_type AS ENUM (
    'video',
    'audio',
    'subtitle'
);

CREATE TABLE admin_logs (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    level admin_log_level NOT NULL,
    category admin_log_category NOT NULL,
    message text NOT NULL,
    details jsonb,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE applied_nfos (
    id uuid NOT NULL,
    library_id uuid NOT NULL,
    path text NOT NULL,
    size_bytes bigint NOT NULL,
    content_hash text NOT NULL,
    change_stamp text,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT applied_nfos_size CHECK ((size_bytes >= 0))
);

CREATE TABLE collection_movies (
    movie_id uuid NOT NULL,
    collection_id uuid NOT NULL
);

CREATE TABLE collections (
    id uuid NOT NULL,
    external_ref text NOT NULL,
    name text NOT NULL,
    poster_url text,
    backdrop_url text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE credits (
    id uuid NOT NULL,
    person_id uuid NOT NULL,
    movie_id uuid,
    show_id uuid,
    kind text NOT NULL,
    "character" text,
    billing_order integer,
    job text,
    department text,
    CONSTRAINT credits_cast_columns CHECK (((kind <> 'cast'::text) OR ((billing_order IS NOT NULL) AND (billing_order >= 0) AND (job IS NULL) AND (department IS NULL)))),
    CONSTRAINT credits_crew_columns CHECK (((kind <> 'crew'::text) OR ((job IS NOT NULL) AND ("character" IS NULL) AND (billing_order IS NULL)))),
    CONSTRAINT credits_kind CHECK ((kind = ANY (ARRAY['cast'::text, 'crew'::text]))),
    CONSTRAINT credits_one_title CHECK (((movie_id IS NULL) <> (show_id IS NULL)))
);

CREATE TABLE device_auths (
    handle_hash text NOT NULL,
    device_code text NOT NULL,
    user_code text NOT NULL,
    verification_uri text NOT NULL,
    verification_uri_complete text,
    interval_secs integer NOT NULL,
    next_poll_at timestamp with time zone NOT NULL,
    created_at timestamp with time zone NOT NULL,
    expires_at timestamp with time zone NOT NULL
);

CREATE TABLE episodes (
    id uuid NOT NULL,
    season_id uuid NOT NULL,
    episode_number integer NOT NULL,
    title text NOT NULL,
    description text,
    air_date date,
    runtime_mins integer,
    thumbnail_url text,
    created_at timestamp with time zone NOT NULL,
    numbering text DEFAULT 'standard'::text NOT NULL,
    absolute_number integer,
    absolute_season_number integer,
    CONSTRAINT episodes_absolute_number CHECK ((absolute_number > 0)),
    CONSTRAINT episodes_absolute_place CHECK (((absolute_number IS NULL) = (absolute_season_number IS NULL))),
    CONSTRAINT episodes_absolute_season_number CHECK ((absolute_season_number >= 0)),
    CONSTRAINT episodes_numbering CHECK ((numbering = ANY (ARRAY['standard'::text, 'daily'::text, 'absolute'::text])))
);

CREATE TABLE file_chapters (
    file_id uuid NOT NULL,
    chapter_index integer NOT NULL,
    start_ms bigint NOT NULL,
    end_ms bigint NOT NULL,
    title text,
    CONSTRAINT file_chapters_chapter_index CHECK ((chapter_index >= 0)),
    CONSTRAINT file_chapters_span CHECK (((start_ms >= 0) AND (end_ms >= start_ms)))
);

CREATE TABLE file_marker_detections (
    file_id uuid NOT NULL,
    file_hash bigint NOT NULL,
    detected_at timestamp with time zone NOT NULL
);

CREATE TABLE file_markers (
    file_id uuid NOT NULL,
    kind text NOT NULL,
    start_ms bigint NOT NULL,
    end_ms bigint NOT NULL,
    source text NOT NULL,
    CONSTRAINT file_markers_kind CHECK ((kind = ANY (ARRAY['recap'::text, 'intro'::text, 'credits'::text, 'preview'::text]))),
    CONSTRAINT file_markers_source CHECK ((source = ANY (ARRAY['admin'::text, 'detected'::text]))),
    CONSTRAINT file_markers_span CHECK (((start_ms >= 0) AND (end_ms > start_ms)))
);

CREATE TABLE file_trickplay (
    file_id uuid NOT NULL,
    file_hash bigint NOT NULL,
    interval_ms integer,
    tile_width integer,
    tile_height integer,
    columns integer,
    rows integer,
    tile_count integer,
    generated_at timestamp with time zone NOT NULL,
    CONSTRAINT file_trickplay_layout CHECK (((num_nulls(interval_ms, tile_width, tile_height, columns, rows, tile_count) = 6) OR ((num_nulls(interval_ms, tile_width, tile_height, columns, rows, tile_count) = 0) AND (interval_ms > 0) AND (tile_width > 0) AND (tile_height > 0) AND (columns > 0) AND (rows > 0) AND (tile_count > 0))))
);

CREATE TABLE files (
    id uuid NOT NULL,
    movie_entry_id uuid,
    episode_id uuid,
    library_id uuid NOT NULL,
    file_path text NOT NULL,
    file_size bigint NOT NULL,
    mime_type text,
    hash_xxh3 bigint NOT NULL,
    duration_secs double precision,
    container_format text,
    language text,
    quality text,
    release_group text,
    scanned_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    file_status file_status DEFAULT 'known'::file_status NOT NULL,
    mtime timestamp with time zone,
    missing_since timestamp with time zone,
    last_episode_number integer,
    classifier_version smallint DEFAULT 0 NOT NULL,
    container_tags jsonb,
    inode bigint,
    ctime timestamp with time zone,
    part_number integer,
    CONSTRAINT chk_files_identity_whole CHECK (((inode IS NULL) = (ctime IS NULL))),
    CONSTRAINT files_check CHECK ((((file_status = 'unknown'::file_status) AND (movie_entry_id IS NULL) AND (episode_id IS NULL)) OR ((movie_entry_id IS NOT NULL) AND (episode_id IS NULL)) OR ((movie_entry_id IS NULL) AND (episode_id IS NOT NULL)))),
    CONSTRAINT files_container_tags_object CHECK ((jsonb_typeof(container_tags) = 'object'::text)),
    CONSTRAINT files_last_episode_requires_episode CHECK (((last_episode_number IS NULL) OR (episode_id IS NOT NULL))),
    CONSTRAINT files_part_number_requires_movie CHECK (((part_number IS NULL) OR ((movie_entry_id IS NOT NULL) AND (part_number >= 1))))
);

CREATE TABLE genres (
    id uuid NOT NULL,
    name text NOT NULL,
    slug text NOT NULL
);

CREATE TABLE libraries (
    id uuid NOT NULL,
    name text NOT NULL,
    description text,
    root_path text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    last_scan_started_at timestamp with time zone,
    last_scan_finished_at timestamp with time zone,
    last_scan_file_count integer
);

CREATE TABLE library_movies (
    library_id uuid NOT NULL,
    movie_id uuid NOT NULL
);

CREATE TABLE library_shows (
    library_id uuid NOT NULL,
    show_id uuid NOT NULL
);

CREATE TABLE media_streams (
    id uuid NOT NULL,
    file_id uuid NOT NULL,
    stream_index integer NOT NULL,
    stream_type stream_type NOT NULL,
    codec text NOT NULL,
    language text,
    title text,
    is_default boolean DEFAULT false NOT NULL,
    is_forced boolean DEFAULT false NOT NULL,
    width integer,
    height integer,
    frame_rate double precision,
    bit_rate bigint,
    color_space text,
    color_range text,
    hdr_format text,
    channels integer,
    sample_rate integer,
    channel_layout text,
    is_hearing_impaired boolean DEFAULT false NOT NULL
);

CREATE TABLE metadata_enrichment (
    id uuid NOT NULL,
    movie_id uuid,
    show_id uuid,
    status enrichment_status DEFAULT 'pending'::enrichment_status NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt_at timestamp with time zone,
    enriched_at timestamp with time zone,
    match_confidence real,
    matched_ref text,
    force_refresh boolean DEFAULT false NOT NULL,
    last_error text,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    locked_fields text[] DEFAULT '{}'::text[] NOT NULL,
    CONSTRAINT metadata_enrichment_check CHECK ((((movie_id IS NOT NULL) AND (show_id IS NULL)) OR ((movie_id IS NULL) AND (show_id IS NOT NULL)))),
    CONSTRAINT metadata_enrichment_locked_fields CHECK ((locked_fields <@ ARRAY['title'::text, 'original_title'::text, 'description'::text, 'year'::text, 'release_date'::text, 'runtime'::text, 'poster'::text, 'backdrop'::text, 'rating'::text, 'genres'::text]))
);

CREATE TABLE movie_entries (
    id uuid NOT NULL,
    library_id uuid NOT NULL,
    movie_id uuid NOT NULL,
    edition text,
    created_at timestamp with time zone NOT NULL
);

CREATE TABLE movie_genres (
    movie_id uuid NOT NULL,
    genre_id uuid NOT NULL
);

CREATE TABLE movies (
    id uuid NOT NULL,
    title text NOT NULL,
    title_localized text,
    description text,
    year integer,
    release_date date,
    runtime_mins integer,
    poster_url text,
    backdrop_url text,
    tmdb_id integer,
    imdb_id text,
    tvdb_id integer,
    rating_tmdb real,
    rating_imdb real,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    anilist_id integer,
    identity_key text,
    identity_key_version smallint DEFAULT 0 NOT NULL,
    pinned_ref text,
    pin_source text,
    content_rating text,
    CONSTRAINT movies_content_rating_length CHECK (((char_length(content_rating) >= 1) AND (char_length(content_rating) <= 32))),
    CONSTRAINT movies_pin_has_source CHECK (((pinned_ref IS NULL) = (pin_source IS NULL))),
    CONSTRAINT movies_pin_source CHECK ((pin_source = ANY (ARRAY['nfo'::text, 'admin'::text])))
);

CREATE TABLE pending_auths (
    state character varying NOT NULL,
    nonce character varying NOT NULL,
    pkce_verifier character varying NOT NULL,
    redirect_path character varying,
    created_at timestamp with time zone NOT NULL,
    expires_at timestamp with time zone NOT NULL
);

CREATE TABLE people (
    id uuid NOT NULL,
    external_ref text NOT NULL,
    name text NOT NULL,
    profile_url text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE playback_rebuffer_counts (
    day date NOT NULL,
    client_kind text NOT NULL,
    container text NOT NULL,
    video_codec text NOT NULL,
    height_class text NOT NULL,
    bitrate_class text NOT NULL,
    events bigint NOT NULL,
    total_ms bigint NOT NULL,
    lt_1s bigint NOT NULL,
    s1_3 bigint NOT NULL,
    s3_10 bigint NOT NULL,
    s10_30 bigint NOT NULL,
    ge_30s bigint NOT NULL,
    CONSTRAINT playback_rebuffer_counts_events_check CHECK ((events >= 0)),
    CONSTRAINT playback_rebuffer_counts_ge_30s_check CHECK ((ge_30s >= 0)),
    CONSTRAINT playback_rebuffer_counts_lt_1s_check CHECK ((lt_1s >= 0)),
    CONSTRAINT playback_rebuffer_counts_s10_30_check CHECK ((s10_30 >= 0)),
    CONSTRAINT playback_rebuffer_counts_s1_3_check CHECK ((s1_3 >= 0)),
    CONSTRAINT playback_rebuffer_counts_s3_10_check CHECK ((s3_10 >= 0)),
    CONSTRAINT playback_rebuffer_counts_total_ms_check CHECK ((total_ms >= 0))
);

CREATE TABLE playback_start_counts (
    day date NOT NULL,
    client_kind text NOT NULL,
    outcome text NOT NULL,
    reason text NOT NULL,
    stage text NOT NULL,
    container text NOT NULL,
    video_codec text NOT NULL,
    audio_codec text NOT NULL,
    height_class text NOT NULL,
    count bigint NOT NULL,
    CONSTRAINT playback_start_counts_count_check CHECK ((count >= 0)),
    CONSTRAINT playback_start_counts_outcome_coherent CHECK ((((outcome = 'started'::text) = (reason = 'none'::text)) AND ((outcome = 'started'::text) = (stage = 'none'::text))))
);

CREATE TABLE playback_switch_counts (
    day date NOT NULL,
    client_kind text NOT NULL,
    trigger text NOT NULL,
    from_height_class text NOT NULL,
    to_height_class text NOT NULL,
    count bigint NOT NULL,
    CONSTRAINT playback_switch_counts_count_check CHECK ((count >= 0))
);

CREATE TABLE seaql_migrations (
    version character varying NOT NULL,
    applied_at bigint NOT NULL
);

CREATE TABLE seasons (
    id uuid NOT NULL,
    show_id uuid NOT NULL,
    season_number integer NOT NULL,
    poster_url text,
    first_aired date,
    last_aired date
);

CREATE TABLE sessions (
    id uuid NOT NULL,
    user_id uuid NOT NULL,
    token_hash character varying NOT NULL,
    device_hash character varying NOT NULL,
    ip character varying NOT NULL,
    created_at timestamp with time zone NOT NULL,
    last_active timestamp with time zone NOT NULL,
    idle_expires_at timestamp with time zone NOT NULL,
    absolute_expires_at timestamp with time zone NOT NULL
);

CREATE TABLE show_genres (
    show_id uuid NOT NULL,
    genre_id uuid NOT NULL
);

CREATE TABLE shows (
    id uuid NOT NULL,
    title text NOT NULL,
    title_localized text,
    description text,
    year integer,
    poster_url text,
    backdrop_url text,
    tmdb_id integer,
    imdb_id text,
    tvdb_id integer,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    anilist_id integer,
    identity_key text,
    identity_key_version smallint DEFAULT 0 NOT NULL,
    pinned_ref text,
    pin_source text,
    rating_tmdb real,
    content_rating text,
    CONSTRAINT shows_content_rating_length CHECK (((char_length(content_rating) >= 1) AND (char_length(content_rating) <= 32))),
    CONSTRAINT shows_pin_has_source CHECK (((pinned_ref IS NULL) = (pin_source IS NULL))),
    CONSTRAINT shows_pin_source CHECK ((pin_source = ANY (ARRAY['nfo'::text, 'admin'::text])))
);

CREATE TABLE sidecar_subtitles (
    id uuid NOT NULL,
    file_id uuid NOT NULL,
    library_id uuid NOT NULL,
    path text NOT NULL,
    format text NOT NULL,
    language text,
    title text,
    is_forced boolean DEFAULT false NOT NULL,
    is_sdh boolean DEFAULT false NOT NULL,
    is_default boolean DEFAULT false NOT NULL,
    size_bytes bigint NOT NULL,
    mtime timestamp with time zone,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT sidecar_subtitles_format CHECK ((format = ANY (ARRAY['srt'::text, 'vtt'::text, 'ass'::text, 'ssa'::text]))),
    CONSTRAINT sidecar_subtitles_size CHECK ((size_bytes >= 0))
);

CREATE TABLE user_access_policies (
    user_id uuid NOT NULL,
    all_libraries boolean NOT NULL,
    max_content_rating text,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT user_access_policies_max_content_rating CHECK ((max_content_rating = ANY (ARRAY['all_ages'::text, 'older_children'::text, 'parental_guidance'::text, 'teen'::text, 'mature'::text, 'adult'::text])))
);

CREATE TABLE user_language_preferences (
    user_id uuid NOT NULL,
    audio_languages text[] NOT NULL,
    subtitle_languages text[] NOT NULL,
    subtitle_mode text NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT user_language_preferences_audio_languages CHECK (((cardinality(audio_languages) <= 16) AND (array_to_string(audio_languages, ','::text) ~ '^([a-z]{3}(,[a-z]{3})*)?$'::text) AND (char_length(array_to_string(audio_languages, ','::text)) = GREATEST(((cardinality(audio_languages) * 4) - 1), 0)))),
    CONSTRAINT user_language_preferences_subtitle_languages CHECK (((cardinality(subtitle_languages) <= 16) AND (array_to_string(subtitle_languages, ','::text) ~ '^([a-z]{3}(,[a-z]{3})*)?$'::text) AND (char_length(array_to_string(subtitle_languages, ','::text)) = GREATEST(((cardinality(subtitle_languages) * 4) - 1), 0)))),
    CONSTRAINT user_language_preferences_subtitle_mode CHECK ((subtitle_mode = ANY (ARRAY['off'::text, 'forced_only'::text, 'on'::text])))
);

CREATE TABLE user_library_access (
    user_id uuid NOT NULL,
    library_id uuid NOT NULL
);

CREATE TABLE user_list_entries (
    id uuid NOT NULL,
    user_id uuid NOT NULL,
    list text NOT NULL,
    movie_id uuid,
    show_id uuid,
    added_at timestamp with time zone NOT NULL,
    CONSTRAINT user_list_entries_list CHECK ((list = ANY (ARRAY['watchlist'::text, 'favourites'::text]))),
    CONSTRAINT user_list_entries_one_title CHECK (((movie_id IS NULL) <> (show_id IS NULL)))
);

CREATE TABLE users (
    id uuid NOT NULL,
    email character varying,
    is_admin boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    oidc_issuer character varying NOT NULL,
    oidc_subject character varying NOT NULL,
    display_name character varying NOT NULL,
    avatar_url character varying,
    disabled boolean DEFAULT false NOT NULL
);

CREATE TABLE watch_state (
    id uuid NOT NULL,
    user_id uuid NOT NULL,
    movie_id uuid,
    episode_id uuid,
    show_id uuid,
    last_file_id uuid,
    position_secs double precision DEFAULT 0 NOT NULL,
    duration_secs double precision,
    completed boolean DEFAULT false NOT NULL,
    play_count integer DEFAULT 0 NOT NULL,
    last_played_at timestamp with time zone NOT NULL,
    dismissed_at timestamp with time zone,
    CONSTRAINT chk_watch_state_duration CHECK (((duration_secs IS NULL) OR ((duration_secs > (0)::double precision) AND (duration_secs < 'Infinity'::double precision)))),
    CONSTRAINT chk_watch_state_episode_show CHECK (((episode_id IS NULL) = (show_id IS NULL))),
    CONSTRAINT chk_watch_state_one_title CHECK (((movie_id IS NULL) <> (episode_id IS NULL))),
    CONSTRAINT chk_watch_state_play_count CHECK ((play_count >= 0)),
    CONSTRAINT chk_watch_state_position CHECK (((position_secs >= (0)::double precision) AND (position_secs < 'Infinity'::double precision)))
);

ALTER TABLE ONLY admin_logs
    ADD CONSTRAINT admin_logs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY applied_nfos
    ADD CONSTRAINT applied_nfos_path_unique UNIQUE (path);

ALTER TABLE ONLY applied_nfos
    ADD CONSTRAINT applied_nfos_pkey PRIMARY KEY (id);

ALTER TABLE ONLY collection_movies
    ADD CONSTRAINT collection_movies_pkey PRIMARY KEY (movie_id);

ALTER TABLE ONLY collections
    ADD CONSTRAINT collections_external_ref_key UNIQUE (external_ref);

ALTER TABLE ONLY collections
    ADD CONSTRAINT collections_pkey PRIMARY KEY (id);

ALTER TABLE ONLY credits
    ADD CONSTRAINT credits_pkey PRIMARY KEY (id);

ALTER TABLE ONLY device_auths
    ADD CONSTRAINT device_auths_pkey PRIMARY KEY (handle_hash);

ALTER TABLE ONLY episodes
    ADD CONSTRAINT episodes_pkey PRIMARY KEY (id);

ALTER TABLE ONLY file_chapters
    ADD CONSTRAINT file_chapters_pkey PRIMARY KEY (file_id, chapter_index);

ALTER TABLE ONLY file_marker_detections
    ADD CONSTRAINT file_marker_detections_pkey PRIMARY KEY (file_id);

ALTER TABLE ONLY file_markers
    ADD CONSTRAINT file_markers_pkey PRIMARY KEY (file_id, kind);

ALTER TABLE ONLY file_trickplay
    ADD CONSTRAINT file_trickplay_pkey PRIMARY KEY (file_id);

ALTER TABLE ONLY files
    ADD CONSTRAINT files_pkey PRIMARY KEY (id);

ALTER TABLE ONLY genres
    ADD CONSTRAINT genres_name_key UNIQUE (name);

ALTER TABLE ONLY genres
    ADD CONSTRAINT genres_pkey PRIMARY KEY (id);

ALTER TABLE ONLY genres
    ADD CONSTRAINT genres_slug_key UNIQUE (slug);

ALTER TABLE ONLY libraries
    ADD CONSTRAINT libraries_pkey PRIMARY KEY (id);

ALTER TABLE ONLY libraries
    ADD CONSTRAINT libraries_root_path_key UNIQUE (root_path);

ALTER TABLE ONLY library_movies
    ADD CONSTRAINT library_movies_pkey PRIMARY KEY (library_id, movie_id);

ALTER TABLE ONLY library_shows
    ADD CONSTRAINT library_shows_pkey PRIMARY KEY (library_id, show_id);

ALTER TABLE ONLY media_streams
    ADD CONSTRAINT media_streams_pkey PRIMARY KEY (id);

ALTER TABLE ONLY metadata_enrichment
    ADD CONSTRAINT metadata_enrichment_pkey PRIMARY KEY (id);

ALTER TABLE ONLY movie_entries
    ADD CONSTRAINT movie_entries_pkey PRIMARY KEY (id);

ALTER TABLE ONLY movie_genres
    ADD CONSTRAINT movie_genres_pkey PRIMARY KEY (movie_id, genre_id);

ALTER TABLE ONLY movies
    ADD CONSTRAINT movies_anilist_id_key UNIQUE (anilist_id);

ALTER TABLE ONLY movies
    ADD CONSTRAINT movies_imdb_id_key UNIQUE (imdb_id);

ALTER TABLE ONLY movies
    ADD CONSTRAINT movies_pkey PRIMARY KEY (id);

ALTER TABLE ONLY movies
    ADD CONSTRAINT movies_tmdb_id_key UNIQUE (tmdb_id);

ALTER TABLE ONLY movies
    ADD CONSTRAINT movies_tvdb_id_key UNIQUE (tvdb_id);

ALTER TABLE ONLY pending_auths
    ADD CONSTRAINT pending_auths_pkey PRIMARY KEY (state);

ALTER TABLE ONLY people
    ADD CONSTRAINT people_external_ref_key UNIQUE (external_ref);

ALTER TABLE ONLY people
    ADD CONSTRAINT people_pkey PRIMARY KEY (id);

ALTER TABLE ONLY playback_rebuffer_counts
    ADD CONSTRAINT playback_rebuffer_counts_pkey PRIMARY KEY (day, client_kind, container, video_codec, height_class, bitrate_class);

ALTER TABLE ONLY playback_start_counts
    ADD CONSTRAINT playback_start_counts_pkey PRIMARY KEY (day, client_kind, outcome, reason, stage, container, video_codec, audio_codec, height_class);

ALTER TABLE ONLY playback_switch_counts
    ADD CONSTRAINT playback_switch_counts_pkey PRIMARY KEY (day, client_kind, trigger, from_height_class, to_height_class);

ALTER TABLE ONLY seaql_migrations
    ADD CONSTRAINT seaql_migrations_pkey PRIMARY KEY (version);

ALTER TABLE ONLY seasons
    ADD CONSTRAINT seasons_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sessions
    ADD CONSTRAINT sessions_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sessions
    ADD CONSTRAINT sessions_token_hash_key UNIQUE (token_hash);

ALTER TABLE ONLY show_genres
    ADD CONSTRAINT show_genres_pkey PRIMARY KEY (show_id, genre_id);

ALTER TABLE ONLY shows
    ADD CONSTRAINT shows_anilist_id_key UNIQUE (anilist_id);

ALTER TABLE ONLY shows
    ADD CONSTRAINT shows_imdb_id_key UNIQUE (imdb_id);

ALTER TABLE ONLY shows
    ADD CONSTRAINT shows_pkey PRIMARY KEY (id);

ALTER TABLE ONLY shows
    ADD CONSTRAINT shows_tmdb_id_key UNIQUE (tmdb_id);

ALTER TABLE ONLY shows
    ADD CONSTRAINT shows_tvdb_id_key UNIQUE (tvdb_id);

ALTER TABLE ONLY sidecar_subtitles
    ADD CONSTRAINT sidecar_subtitles_path_unique UNIQUE (path);

ALTER TABLE ONLY sidecar_subtitles
    ADD CONSTRAINT sidecar_subtitles_pkey PRIMARY KEY (id);

ALTER TABLE ONLY user_access_policies
    ADD CONSTRAINT user_access_policies_pkey PRIMARY KEY (user_id);

ALTER TABLE ONLY user_language_preferences
    ADD CONSTRAINT user_language_preferences_pkey PRIMARY KEY (user_id);

ALTER TABLE ONLY user_library_access
    ADD CONSTRAINT user_library_access_pkey PRIMARY KEY (user_id, library_id);

ALTER TABLE ONLY user_list_entries
    ADD CONSTRAINT user_list_entries_pkey PRIMARY KEY (id);

ALTER TABLE ONLY users
    ADD CONSTRAINT users_pkey PRIMARY KEY (id);

ALTER TABLE ONLY watch_state
    ADD CONSTRAINT watch_state_pkey PRIMARY KEY (id);

CREATE INDEX idx_admin_logs_created_at ON admin_logs USING btree (created_at DESC);

CREATE INDEX idx_admin_logs_level ON admin_logs USING btree (level);

CREATE INDEX idx_applied_nfos_library_id ON applied_nfos USING btree (library_id);

CREATE INDEX idx_collection_movies_collection_id ON collection_movies USING btree (collection_id);

CREATE INDEX idx_credits_movie_id ON credits USING btree (movie_id);

CREATE INDEX idx_credits_person_id ON credits USING btree (person_id);

CREATE INDEX idx_credits_show_id ON credits USING btree (show_id);

CREATE INDEX idx_device_auths_expires_at ON device_auths USING btree (expires_at);

CREATE INDEX idx_episodes_absolute_number ON episodes USING btree (absolute_number) WHERE (absolute_number IS NOT NULL);

CREATE INDEX idx_episodes_season_id ON episodes USING btree (season_id);

CREATE UNIQUE INDEX idx_episodes_unique ON episodes USING btree (season_id, episode_number);

CREATE INDEX idx_files_episode_id ON files USING btree (episode_id);

CREATE INDEX idx_files_hash ON files USING btree (hash_xxh3);

CREATE INDEX idx_files_library_id ON files USING btree (library_id);

CREATE INDEX idx_files_movie_entry_id ON files USING btree (movie_entry_id);

CREATE UNIQUE INDEX idx_files_path_unique ON files USING btree (file_path);

CREATE INDEX idx_library_movies_movie_id ON library_movies USING btree (movie_id);

CREATE INDEX idx_library_shows_show_id ON library_shows USING btree (show_id);

CREATE INDEX idx_media_streams_file_id ON media_streams USING btree (file_id);

CREATE INDEX idx_media_streams_language ON media_streams USING btree (language);

CREATE INDEX idx_media_streams_type ON media_streams USING btree (stream_type);

CREATE UNIQUE INDEX idx_media_streams_unique ON media_streams USING btree (file_id, stream_index);

CREATE INDEX idx_metadata_enrichment_due ON metadata_enrichment USING btree (status, next_attempt_at);

CREATE INDEX idx_metadata_enrichment_list ON metadata_enrichment USING btree (status, updated_at DESC, id DESC);

CREATE UNIQUE INDEX idx_metadata_enrichment_movie_id ON metadata_enrichment USING btree (movie_id);

CREATE INDEX idx_metadata_enrichment_recent ON metadata_enrichment USING btree (updated_at DESC, id DESC);

CREATE UNIQUE INDEX idx_metadata_enrichment_show_id ON metadata_enrichment USING btree (show_id);

CREATE INDEX idx_movie_entries_library_id ON movie_entries USING btree (library_id);

CREATE INDEX idx_movie_entries_movie_id ON movie_entries USING btree (movie_id);

CREATE UNIQUE INDEX idx_movie_entries_unique ON movie_entries USING btree (library_id, movie_id, edition) NULLS NOT DISTINCT;

CREATE INDEX idx_movie_genres_genre_id ON movie_genres USING btree (genre_id);

CREATE INDEX idx_movies_added_sort ON movies USING btree (created_at, id);

CREATE UNIQUE INDEX idx_movies_identity_key ON movies USING btree (identity_key);

CREATE INDEX idx_movies_imdb_id ON movies USING btree (imdb_id);

CREATE UNIQUE INDEX idx_movies_pinned_ref ON movies USING btree (pinned_ref);

CREATE INDEX idx_movies_rating_floor ON movies USING btree (COALESCE(rating_tmdb, (0)::real));

CREATE INDEX idx_movies_title_sort ON movies USING btree (lower(title), id);

CREATE INDEX idx_movies_title_trgm ON movies USING gin (title gin_trgm_ops);

CREATE INDEX idx_movies_tmdb_id ON movies USING btree (tmdb_id);

CREATE INDEX idx_movies_year ON movies USING btree (year);

CREATE INDEX idx_pending_auths_expires_at ON pending_auths USING btree (expires_at);

CREATE INDEX idx_people_name_trgm ON people USING gin (name gin_trgm_ops);

CREATE INDEX idx_seasons_show_id ON seasons USING btree (show_id);

CREATE UNIQUE INDEX idx_seasons_unique ON seasons USING btree (show_id, season_number);

CREATE INDEX idx_sessions_idle_expires_at ON sessions USING btree (idle_expires_at);

CREATE INDEX idx_sessions_user_id ON sessions USING btree (user_id);

CREATE INDEX idx_show_genres_genre_id ON show_genres USING btree (genre_id);

CREATE INDEX idx_shows_added_sort ON shows USING btree (created_at, id);

CREATE UNIQUE INDEX idx_shows_identity_key ON shows USING btree (identity_key);

CREATE INDEX idx_shows_imdb_id ON shows USING btree (imdb_id);

CREATE UNIQUE INDEX idx_shows_pinned_ref ON shows USING btree (pinned_ref);

CREATE INDEX idx_shows_rating_floor ON shows USING btree (COALESCE(rating_tmdb, (0)::real));

CREATE INDEX idx_shows_title_sort ON shows USING btree (lower(title), id);

CREATE INDEX idx_shows_title_trgm ON shows USING gin (title gin_trgm_ops);

CREATE INDEX idx_shows_tmdb_id ON shows USING btree (tmdb_id);

CREATE INDEX idx_shows_year ON shows USING btree (year);

CREATE INDEX idx_sidecar_subtitles_file_id ON sidecar_subtitles USING btree (file_id);

CREATE INDEX idx_sidecar_subtitles_library_id ON sidecar_subtitles USING btree (library_id);

CREATE INDEX idx_user_library_access_library_id ON user_library_access USING btree (library_id);

CREATE INDEX idx_user_list_entries_movie_id ON user_list_entries USING btree (movie_id);

CREATE INDEX idx_user_list_entries_page ON user_list_entries USING btree (user_id, list, added_at DESC, id DESC);

CREATE INDEX idx_user_list_entries_show_id ON user_list_entries USING btree (show_id);

CREATE UNIQUE INDEX idx_user_list_entries_user_movie ON user_list_entries USING btree (user_id, list, movie_id);

CREATE UNIQUE INDEX idx_user_list_entries_user_show ON user_list_entries USING btree (user_id, list, show_id);

CREATE UNIQUE INDEX idx_users_oidc_identity ON users USING btree (oidc_issuer, oidc_subject);

CREATE UNIQUE INDEX idx_watch_state_user_episode ON watch_state USING btree (user_id, episode_id);

CREATE UNIQUE INDEX idx_watch_state_user_movie ON watch_state USING btree (user_id, movie_id);

CREATE INDEX idx_watch_state_user_played ON watch_state USING btree (user_id, last_played_at DESC, id DESC);

CREATE INDEX idx_watch_state_user_show ON watch_state USING btree (user_id, show_id);

ALTER TABLE ONLY applied_nfos
    ADD CONSTRAINT applied_nfos_library_id_fkey FOREIGN KEY (library_id) REFERENCES libraries(id) ON DELETE CASCADE;

ALTER TABLE ONLY collection_movies
    ADD CONSTRAINT collection_movies_collection_id_fkey FOREIGN KEY (collection_id) REFERENCES collections(id) ON DELETE CASCADE;

ALTER TABLE ONLY collection_movies
    ADD CONSTRAINT collection_movies_movie_id_fkey FOREIGN KEY (movie_id) REFERENCES movies(id) ON DELETE CASCADE;

ALTER TABLE ONLY credits
    ADD CONSTRAINT credits_movie_id_fkey FOREIGN KEY (movie_id) REFERENCES movies(id) ON DELETE CASCADE;

ALTER TABLE ONLY credits
    ADD CONSTRAINT credits_person_id_fkey FOREIGN KEY (person_id) REFERENCES people(id) ON DELETE CASCADE;

ALTER TABLE ONLY credits
    ADD CONSTRAINT credits_show_id_fkey FOREIGN KEY (show_id) REFERENCES shows(id) ON DELETE CASCADE;

ALTER TABLE ONLY episodes
    ADD CONSTRAINT episodes_season_id_fkey FOREIGN KEY (season_id) REFERENCES seasons(id) ON DELETE CASCADE;

ALTER TABLE ONLY file_chapters
    ADD CONSTRAINT file_chapters_file_id_fkey FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE;

ALTER TABLE ONLY file_marker_detections
    ADD CONSTRAINT file_marker_detections_file_id_fkey FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE;

ALTER TABLE ONLY file_markers
    ADD CONSTRAINT file_markers_file_id_fkey FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE;

ALTER TABLE ONLY file_trickplay
    ADD CONSTRAINT file_trickplay_file_id_fkey FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE;

ALTER TABLE ONLY files
    ADD CONSTRAINT files_episode_id_fkey FOREIGN KEY (episode_id) REFERENCES episodes(id) ON DELETE CASCADE;

ALTER TABLE ONLY files
    ADD CONSTRAINT files_library_id_fkey FOREIGN KEY (library_id) REFERENCES libraries(id) ON DELETE CASCADE;

ALTER TABLE ONLY files
    ADD CONSTRAINT files_movie_entry_id_fkey FOREIGN KEY (movie_entry_id) REFERENCES movie_entries(id) ON DELETE CASCADE;

ALTER TABLE ONLY sessions
    ADD CONSTRAINT fk_sessions_user_id FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY library_movies
    ADD CONSTRAINT library_movies_library_id_fkey FOREIGN KEY (library_id) REFERENCES libraries(id) ON DELETE CASCADE;

ALTER TABLE ONLY library_movies
    ADD CONSTRAINT library_movies_movie_id_fkey FOREIGN KEY (movie_id) REFERENCES movies(id) ON DELETE CASCADE;

ALTER TABLE ONLY library_shows
    ADD CONSTRAINT library_shows_library_id_fkey FOREIGN KEY (library_id) REFERENCES libraries(id) ON DELETE CASCADE;

ALTER TABLE ONLY library_shows
    ADD CONSTRAINT library_shows_show_id_fkey FOREIGN KEY (show_id) REFERENCES shows(id) ON DELETE CASCADE;

ALTER TABLE ONLY media_streams
    ADD CONSTRAINT media_streams_file_id_fkey FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE;

ALTER TABLE ONLY metadata_enrichment
    ADD CONSTRAINT metadata_enrichment_movie_id_fkey FOREIGN KEY (movie_id) REFERENCES movies(id) ON DELETE CASCADE;

ALTER TABLE ONLY metadata_enrichment
    ADD CONSTRAINT metadata_enrichment_show_id_fkey FOREIGN KEY (show_id) REFERENCES shows(id) ON DELETE CASCADE;

ALTER TABLE ONLY movie_entries
    ADD CONSTRAINT movie_entries_library_id_fkey FOREIGN KEY (library_id) REFERENCES libraries(id) ON DELETE CASCADE;

ALTER TABLE ONLY movie_entries
    ADD CONSTRAINT movie_entries_movie_id_fkey FOREIGN KEY (movie_id) REFERENCES movies(id) ON DELETE CASCADE;

ALTER TABLE ONLY movie_genres
    ADD CONSTRAINT movie_genres_genre_id_fkey FOREIGN KEY (genre_id) REFERENCES genres(id) ON DELETE CASCADE;

ALTER TABLE ONLY movie_genres
    ADD CONSTRAINT movie_genres_movie_id_fkey FOREIGN KEY (movie_id) REFERENCES movies(id) ON DELETE CASCADE;

ALTER TABLE ONLY seasons
    ADD CONSTRAINT seasons_show_id_fkey FOREIGN KEY (show_id) REFERENCES shows(id) ON DELETE CASCADE;

ALTER TABLE ONLY show_genres
    ADD CONSTRAINT show_genres_genre_id_fkey FOREIGN KEY (genre_id) REFERENCES genres(id) ON DELETE CASCADE;

ALTER TABLE ONLY show_genres
    ADD CONSTRAINT show_genres_show_id_fkey FOREIGN KEY (show_id) REFERENCES shows(id) ON DELETE CASCADE;

ALTER TABLE ONLY sidecar_subtitles
    ADD CONSTRAINT sidecar_subtitles_file_id_fkey FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE;

ALTER TABLE ONLY sidecar_subtitles
    ADD CONSTRAINT sidecar_subtitles_library_id_fkey FOREIGN KEY (library_id) REFERENCES libraries(id) ON DELETE CASCADE;

ALTER TABLE ONLY user_access_policies
    ADD CONSTRAINT user_access_policies_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY user_language_preferences
    ADD CONSTRAINT user_language_preferences_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY user_library_access
    ADD CONSTRAINT user_library_access_library_id_fkey FOREIGN KEY (library_id) REFERENCES libraries(id) ON DELETE CASCADE;

ALTER TABLE ONLY user_library_access
    ADD CONSTRAINT user_library_access_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY user_list_entries
    ADD CONSTRAINT user_list_entries_movie_id_fkey FOREIGN KEY (movie_id) REFERENCES movies(id) ON DELETE CASCADE;

ALTER TABLE ONLY user_list_entries
    ADD CONSTRAINT user_list_entries_show_id_fkey FOREIGN KEY (show_id) REFERENCES shows(id) ON DELETE CASCADE;

ALTER TABLE ONLY user_list_entries
    ADD CONSTRAINT user_list_entries_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY watch_state
    ADD CONSTRAINT watch_state_episode_id_fkey FOREIGN KEY (episode_id) REFERENCES episodes(id) ON DELETE CASCADE;

ALTER TABLE ONLY watch_state
    ADD CONSTRAINT watch_state_last_file_id_fkey FOREIGN KEY (last_file_id) REFERENCES files(id) ON DELETE SET NULL;

ALTER TABLE ONLY watch_state
    ADD CONSTRAINT watch_state_movie_id_fkey FOREIGN KEY (movie_id) REFERENCES movies(id) ON DELETE CASCADE;

ALTER TABLE ONLY watch_state
    ADD CONSTRAINT watch_state_show_id_fkey FOREIGN KEY (show_id) REFERENCES shows(id) ON DELETE CASCADE;

ALTER TABLE ONLY watch_state
    ADD CONSTRAINT watch_state_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

INSERT INTO seaql_migrations VALUES ('m20260209_000001_create_schema', 0);
INSERT INTO seaql_migrations VALUES ('m20260210_000001_create_users', 0);
INSERT INTO seaql_migrations VALUES ('m20260212_000001_ensure_cascade', 0);
INSERT INTO seaql_migrations VALUES ('m20260222_000001_create_admin_log', 0);
INSERT INTO seaql_migrations VALUES ('m20260522_000001_add_file_mtime', 0);
INSERT INTO seaql_migrations VALUES ('m20260704_000001_drop_stream_cache', 0);
INSERT INTO seaql_migrations VALUES ('m20260704_000002_create_sessions', 0);
INSERT INTO seaql_migrations VALUES ('m20260704_000003_metadata_enrichment', 0);
INSERT INTO seaql_migrations VALUES ('m20260704_000004_add_enrichment_admin_log_category', 0);
INSERT INTO seaql_migrations VALUES ('m20260704_000005_enable_pg_trgm', 0);
INSERT INTO seaql_migrations VALUES ('m20260704_000006_playback_progress', 0);
INSERT INTO seaql_migrations VALUES ('m20260705_000001_oidc_auth', 0);
INSERT INTO seaql_migrations VALUES ('m20260706_000001_users_oidc_only', 0);
INSERT INTO seaql_migrations VALUES ('m20260711_000001_users_email_optional', 0);
INSERT INTO seaql_migrations VALUES ('m20260711_000002_users_disabled', 0);
INSERT INTO seaql_migrations VALUES ('m20260927_000001_files_missing_since', 0);
INSERT INTO seaql_migrations VALUES ('m20260928_000001_title_identity_key', 0);
INSERT INTO seaql_migrations VALUES ('m20260928_000010_device_auths', 0);
INSERT INTO seaql_migrations VALUES ('m20260929_000001_classifier_v2', 0);
INSERT INTO seaql_migrations VALUES ('m20260930_000001_playback_telemetry', 0);
INSERT INTO seaql_migrations VALUES ('m20261001_000001_files_unique_path', 0);
INSERT INTO seaql_migrations VALUES ('m20261002_000001_nfo_sidecars', 0);
INSERT INTO seaql_migrations VALUES ('m20261003_000001_catalogue_browse', 0);
INSERT INTO seaql_migrations VALUES ('m20261007_000001_files_change_identity', 0);
INSERT INTO seaql_migrations VALUES ('m20261008_000001_tracks_subtitles', 0);
INSERT INTO seaql_migrations VALUES ('m20261009_000001_enrichment_locks', 0);
INSERT INTO seaql_migrations VALUES ('m20261011_000001_watch_state', 0);
INSERT INTO seaql_migrations VALUES ('m20261012_000001_movie_parts', 0);
INSERT INTO seaql_migrations VALUES ('m20261022_000001_browse_filter_indexes', 0);
INSERT INTO seaql_migrations VALUES ('m20261026_000001_people_credits', 0);
INSERT INTO seaql_migrations VALUES ('m20261027_000001_watchlist_favourites_collections', 0);
INSERT INTO seaql_migrations VALUES ('m20261028_000001_user_library_access', 0);
INSERT INTO seaql_migrations VALUES ('m20261029_000001_user_language_preferences', 0);
INSERT INTO seaql_migrations VALUES ('m20261030_000001_chapters_trickplay', 0);
INSERT INTO seaql_migrations VALUES ('m20261031_000001_episode_numbering', 0);
INSERT INTO seaql_migrations VALUES ('m20261101_000001_file_markers', 0);

