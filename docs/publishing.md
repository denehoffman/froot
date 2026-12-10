# Documentation format and hosting options

mdBook builds the [user guide](book/guide/README.md) and
[specialist reference](book/reference/README.md) from the repository's Markdown.
The chapters change with the code and share its review history. Rustdoc
provides the API reference for public types and methods. The Rust examples
in the chapters run through the crate's doctest command.
[Local build instructions](README.md#build-locally)

| Option | What it gives froot | Trade-off |
| --- | --- | --- |
| **mdBook** | A Rust Book-style site with a chapter sidebar and search. A short user guide can sit alongside a specialist reference. | Adds a book build and a hosting decision. Keep the existing Markdown as the source. [mdBook documentation](https://rust-lang.github.io/mdBook/) |
| **Rustdoc guide modules** | Narrative pages next to the API, with intra-doc links and doctests. Useful for compact topics tied to particular types. | Long chapters compete with API navigation. Local Rustdoc works from source, while docs.rs hosts documentation for crates published to crates.io. [Rustdoc book](https://doc.rust-lang.org/rustdoc/write-documentation/what-to-include.html) · [Docs.rs](https://docs.rs/about) |
| **Read the Docs** | Hosts mdBook and builds versions from Git branches or tags. A good fit once readers need separate development and release guides. | Requires a service integration. Private source projects and access-controlled docs require Read the Docs Business. [mdBook hosting](https://docs.readthedocs.com/platform/latest/intro/mdbook.html) · [Versioning](https://docs.readthedocs.com/platform/latest/versions.html) · [Private projects](https://docs.readthedocs.com/platform/stable/guides/creating-project-private-repository.html) |
| **GitHub Pages** | Serves the static output from mdBook with GitHub-based deployment. A simple option for a public manual. | Site visibility is separate from repository visibility. Private publication requires GitHub Enterprise Cloud. [GitHub Pages visibility](https://docs.github.com/en/enterprise-cloud@latest/pages/getting-started-with-github-pages/changing-the-visibility-of-your-github-pages-site) |
| **GitHub Wiki** | Quick browser edits and access tied to the repository when the plan supports private wikis. A fit for informal project notes. | Wiki changes have their own history. Keeping versioned examples and release chapters aligned with code would require a separate workflow. [GitHub Wiki availability and access](https://docs.github.com/en/communities/documenting-your-project-with-wikis/about-wikis) |

Hosting is undecided. The book and API reference build from the checkout.
