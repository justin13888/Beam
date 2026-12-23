package dev.beam.android.lint

import com.android.tools.lint.client.api.IssueRegistry
import com.android.tools.lint.client.api.Vendor
import com.android.tools.lint.detector.api.CURRENT_API
import com.android.tools.lint.detector.api.Issue

/** The checks this module contributes to every Android module's lint. */
public class BeamIssueRegistry : IssueRegistry() {
    override val issues: List<Issue> =
        listOf(
            ComposeHardcodedTextDetector.ISSUE,
            HardcodedDesignValueDetector.COLOR,
            HardcodedDesignValueDetector.TEXT_SIZE,
        )

    override val api: Int = CURRENT_API

    override val vendor: Vendor =
        Vendor(
            vendorName = "Beam",
            identifier = "dev.beam.android.lint",
            feedbackUrl = "https://github.com/justin13888/Beam/issues",
        )
}
