-- What a metadata provider would have written, for the films the Play
-- screenshots show (`mise run android:play:assets`, beam-android/e2e/store).
--
-- The run has no provider token, so scripts/android-e2e.sh applies this to
-- server A's throwaway database once it has indexed the library. Descriptions
-- and years are the films' own. No rating is set: a number here would be made
-- up. Artwork is served by the stack itself, under :artwork.
\set ON_ERROR_STOP on
BEGIN;

CREATE TEMP TABLE film (
    folder text PRIMARY KEY, slug text, title text, year int, genres text[], added int, description text
);
INSERT INTO film VALUES
('Spring (2019)', 'spring', 'Spring', 2019, '{Animation,Fantasy}', 0,
 'A shepherd girl and her dog face ancient spirits in order to continue the cycle of life.'),
('Sprite Fright (2021)', 'sprite-fright', 'Sprite Fright', 2021, '{Animation,Comedy,Horror}', 1,
 'When a group of rowdy teenagers trek into an isolated forest, they discover peaceful mushroom creatures that turn out to be an unexpected force of nature.'),
('Charge (2022)', 'charge', 'Charge', 2022, '{Animation,"Science Fiction"}', 2,
 'In an energy-scarce dystopia, an old destitute man breaks into a battery factory but soon finds himself confronted by a deadly security droid and no way out.'),
('Wing It! (2023)', 'wing-it', 'Wing It!', 2023, '{Animation,Comedy}', 4,
 'An uptight engineer gets an unwelcome visit from an enthusiastic wannabe pilot, and both are launched into the air inside an out-of-control space shuttle.'),
('Coffee Run (2020)', 'coffee-run', 'Coffee Run', 2020, '{Animation,Romance}', 5,
 'Fueled by caffeine, a young woman runs through the bittersweet memories of her past relationship.'),
('Agent 327 Operation Barbershop (2017)', 'agent-327', 'Agent 327: Operation Barbershop', 2017, '{Animation,Action,Comedy}', 6,
 'A secret agent walks into a barbershop that is not what it seems, in a teaser based on Martin Lodewijk''s comics.'),
('Cosmos Laundromat (2015)', 'cosmos-laundromat', 'Cosmos Laundromat', 2015, '{Animation,Fantasy}', 7,
 'On a desolate island, Franck the sheep meets his fate in a quirky salesman, who offers him the gift of a lifetime.'),
('Hero (2018)', 'hero', 'Hero', 2018, '{Animation,Fantasy}', 8,
 'A hand-drawn adventure made in a full 3D pipeline, directed by Daniel Martinez Lara.'),
('Tears of Steel (2012)', 'tears-of-steel', 'Tears of Steel', 2012, '{"Science Fiction"}', 9,
 'In a future Amsterdam, a group of warriors and scientists stage a moment from the past in a desperate attempt to save the world from robots.'),
('Glass Half (2015)', 'glass-half', 'Glass Half', 2015, '{Animation,Comedy}', 10,
 'Two amateur art critics meet in a gallery and argue passionately about the pieces they see, until they find one on which they can agree.'),
('Sintel (2010)', 'sintel', 'Sintel', 2010, '{Animation,Fantasy}', 11,
 'A lonely young woman searches the world for the baby dragon she once befriended.'),
('Big Buck Bunny (2008)', 'big-buck-bunny', 'Big Buck Bunny', 2008, '{Animation,Comedy}', 12,
 'A giant rabbit with a heart bigger than himself has had enough of three rude rodents.'),
('Elephants Dream (2006)', 'elephants-dream', 'Elephants Dream', 2006, '{Animation,"Science Fiction"}', 13,
 'Two men explore a strange, seemingly infinite machine, and do not agree on what they see in it.');

-- Every row has to meet the indexer's: one that matches nothing would be a
-- grey box in a screenshot, so it fails the run here instead.
CREATE TEMP TABLE film_file AS
SELECT film.*, e.movie_id, f.id AS file_id, f.duration_secs
  FROM film
  JOIN files f ON f.file_path LIKE '%/' || film.folder || '/%'
  JOIN movie_entries e ON e.id = f.movie_entry_id;
DO $$ BEGIN
    IF (SELECT count(*) FROM film_file) <> (SELECT count(*) FROM film)
       OR (SELECT count(*) FROM movies) <> (SELECT count(*) FROM film)
       OR (SELECT count(*) FROM shows) <> 1
       OR (SELECT count(*) FROM episodes) <> 2 THEN
        RAISE EXCEPTION 'the indexed library is not the catalogue: % of % films matched, % movies, % shows, % episodes',
            (SELECT count(*) FROM film_file), (SELECT count(*) FROM film), (SELECT count(*) FROM movies),
            (SELECT count(*) FROM shows), (SELECT count(*) FROM episodes);
    END IF;
END $$;

UPDATE movies m
   SET title = f.title, year = f.year, description = f.description,
       runtime_mins = greatest(1, round(f.duration_secs / 60))::int,
       poster_url = :'artwork' || '/' || f.slug || '-poster.webp',
       backdrop_url = :'artwork' || '/' || f.slug || '-still.webp',
       created_at = now() - make_interval(days => f.added)
  FROM film_file f WHERE f.movie_id = m.id;

UPDATE shows
   SET title = 'Caminandes', year = 2013,
       description = 'Koro the llama takes on the obstacles of Patagonia: fences, roads and one very hungry penguin.',
       poster_url = :'artwork' || '/caminandes-2-poster.webp',
       backdrop_url = :'artwork' || '/caminandes-2-still.webp',
       created_at = now() - interval '3 days';
UPDATE episodes
   SET title = CASE episode_number WHEN 2 THEN 'Gran Dillama' ELSE 'Llamigos' END,
       description = CASE episode_number
           WHEN 2 THEN 'Koro meets a fence.'
           ELSE 'It is winter, food is scarce, and Koro is not the only one who wants the last berry.' END,
       runtime_mins = 2,
       thumbnail_url = :'artwork' || '/caminandes-' || episode_number || '-still.webp';

INSERT INTO genres (id, name, slug)
SELECT gen_random_uuid(), name, lower(replace(name, ' ', '-'))
  FROM (SELECT DISTINCT unnest(genres) AS name FROM film) g
    ON CONFLICT DO NOTHING;
INSERT INTO movie_genres (movie_id, genre_id)
SELECT f.movie_id, g.id FROM film_file f JOIN genres g ON g.name = ANY (f.genres)
    ON CONFLICT DO NOTHING;
INSERT INTO show_genres (show_id, genre_id)
SELECT s.id, g.id FROM shows s, genres g WHERE g.name IN ('Animation', 'Comedy')
    ON CONFLICT DO NOTHING;

-- What the viewer has watched. Watch state belongs to a user, and there is
-- none until the first sign-in creates one, so it is written as that happens.
CREATE TABLE store_watched (
    movie_id uuid, episode_id uuid, show_id uuid, file_id uuid,
    duration_secs double precision, share double precision, completed boolean, hours_ago int
);
INSERT INTO store_watched
SELECT movie_id, NULL, NULL, file_id, duration_secs, w.share, w.completed, w.hours_ago
  FROM (VALUES ('sprite-fright', 0.42, false, 2), ('charge', 0.65, false, 26),
               ('tears-of-steel', 0.3, false, 51), ('coffee-run', 0, true, 75),
               ('big-buck-bunny', 0, true, 99), ('hero', 0, true, 123),
               ('elephants-dream', 0, true, 171)) w (slug, share, completed, hours_ago)
  JOIN film_file USING (slug);
INSERT INTO store_watched
SELECT NULL, e.id, s.show_id, f.id, f.duration_secs, 0, true, 28
  FROM episodes e JOIN seasons s ON s.id = e.season_id JOIN files f ON f.episode_id = e.id
 WHERE e.episode_number = 2;

CREATE FUNCTION store_watch() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
    INSERT INTO watch_state (id, user_id, movie_id, episode_id, show_id, last_file_id,
                             position_secs, duration_secs, completed, play_count, last_played_at)
    SELECT gen_random_uuid(), NEW.id, movie_id, episode_id, show_id, file_id,
           duration_secs * share, duration_secs, completed, completed::int,
           now() - make_interval(hours => hours_ago)
      FROM store_watched;
    RETURN NEW;
END $$;
CREATE TRIGGER store_watch AFTER INSERT ON users FOR EACH ROW EXECUTE FUNCTION store_watch();

COMMIT;
