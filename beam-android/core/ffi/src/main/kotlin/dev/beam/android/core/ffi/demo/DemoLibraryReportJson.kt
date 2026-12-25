package dev.beam.android.core.ffi.demo

import org.json.JSONArray
import org.json.JSONObject
import uniffi.beam_client_core.LibraryReport
import uniffi.beam_client_core.NamedCount

/** The report as JSON, under the names a server gives its fields and ranges. */
internal fun LibraryReport.toJson(): JSONObject =
    JSONObject()
        .put("schema_version", schemaVersion.toInt())
        .put("server_version", serverVersion)
        .put("generated_on", generatedOn)
        .put("libraries", libraries.wireName())
        .put("titles", JSONObject().put("movies", movies.wireName()).put("shows", shows.wireName()))
        .put("seasons", seasons.wireName())
        .put("episodes", episodes.wireName())
        .put(
            "files",
            JSONObject()
                .put("movie", movieFiles.wireName())
                .put("episode", episodeFiles.wireName())
                .put("unclassified", unclassifiedFiles.wireName()),
        ).put("containers", containers.toJson())
        .put(
            "codecs",
            JSONObject()
                .put("video", videoCodecs.toJson())
                .put("audio", audioCodecs.toJson())
                .put("subtitle", subtitleCodecs.toJson()),
        ).put(
            "file_sizes",
            JSONArray(
                fileSizes.map {
                    JSONObject().put("bucket", it.range.wireName()).put("count", it.count.wireName())
                },
            ),
        ).put("total_size", totalSize.wireName())

private fun List<NamedCount>.toJson() =
    JSONArray(map { JSONObject().put("name", it.name).put("count", it.count.wireName()) })

/** `FROM1_TO9` as a server spells it: `from_1_to_9`. */
private fun Enum<*>.wireName(): String = name.lowercase().replace(Regex("(?<=[a-z])(?=[0-9])"), "_")
