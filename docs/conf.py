# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
"""Sphinx configuration for the lutshark-index documentation.

The furo theme is coloured with the palette of the web UI
(crates/lutshark-web/static/style.css), including its day/night themes.
"""

project = "lutshark-index"
author = "Mateusz Okulanis"
copyright = "2026, Mateusz Okulanis"  # noqa: A001 - Sphinx config name
release = "0.1.0"

extensions: list[str] = ["sphinx.ext.graphviz"]

# Diagrams are Graphviz, rendered to SVG at build time (no JavaScript).
# Nodes carry their own pastel fill and dark text, edges and labels are a
# mid grey, and the background is transparent, so every diagram reads the
# same in the day and night themes. Colours follow the web UI palette.
graphviz_output_format = "svg"
graphviz_dot_args = [
    "-Gbgcolor=transparent",
    # Relative to _images/, where Sphinx writes the SVG files.
    "-Gstylesheet=../_static/diagram.css",
    "-Gfontname=Helvetica",
    "-Gfontsize=12",
    "-Gfontcolor=#8d97a1",
    "-Gpad=0.2",
    "-Gnodesep=0.35",
    "-Granksep=0.45",
    "-Nshape=box",
    "-Nstyle=rounded,filled",
    "-Nfillcolor=#e5f0fb",
    "-Ncolor=#1a73c8",
    "-Nfontcolor=#1d2329",
    "-Nfontname=Helvetica",
    "-Nfontsize=12",
    "-Nmargin=0.15,0.07",
    "-Ecolor=#8d97a1",
    "-Efontcolor=#8d97a1",
    "-Efontname=Helvetica",
    "-Efontsize=10",
    "-Earrowsize=0.7",
]

exclude_patterns = ["_build", ".venv"]
highlight_language = "none"
nitpicky = True

html_theme = "furo"
html_title = "lutshark-index"
html_logo = "_static/logo.svg"
html_static_path = ["_static"]
html_css_files = ["lutshark.css"]
html_show_sourcelink = True

# Same values as the --bg/--surface/--text/--accent variables of the web UI.
_light = {
    "color-brand-primary": "#1a73c8",
    "color-brand-content": "#1a73c8",
    "color-brand-visited": "#1a73c8",
    "color-foreground-primary": "#1d2329",
    "color-foreground-secondary": "#66707a",
    "color-foreground-muted": "#66707a",
    "color-background-primary": "#ffffff",
    "color-background-secondary": "#f3f5f7",
    "color-background-hover": "#e5f0fb",
    "color-background-border": "#e1e5ea",
    "color-sidebar-background": "#f3f5f7",
    "color-sidebar-background-border": "#e1e5ea",
    "color-sidebar-item-background--current": "#e5f0fb",
    "color-sidebar-item-background--hover": "#ffffff",
    "color-sidebar-link-text--top-level": "#1d2329",
    "color-inline-code-background": "#f8fafb",
    "color-code-background": "#f8fafb",
    "color-admonition-background": "#f8fafb",
    "color-highlighted-background": "#e5f0fb",
}
_dark = {
    "color-brand-primary": "#4ea3ef",
    "color-brand-content": "#4ea3ef",
    "color-brand-visited": "#4ea3ef",
    "color-foreground-primary": "#e3e7eb",
    "color-foreground-secondary": "#8d97a1",
    "color-foreground-muted": "#8d97a1",
    "color-background-primary": "#1d2126",
    "color-background-secondary": "#15181c",
    "color-background-hover": "#1d3247",
    "color-background-border": "#2e343b",
    "color-sidebar-background": "#15181c",
    "color-sidebar-background-border": "#2e343b",
    "color-sidebar-item-background--current": "#1d3247",
    "color-sidebar-item-background--hover": "#23282e",
    "color-sidebar-link-text--top-level": "#e3e7eb",
    "color-inline-code-background": "#23282e",
    "color-code-background": "#23282e",
    "color-admonition-background": "#23282e",
    "color-highlighted-background": "#1d3247",
}
html_theme_options = {
    "light_css_variables": _light,
    "dark_css_variables": _dark,
    "sidebar_hide_name": False,
    "source_repository": "https://github.com/FPGArtktic/lutshark-index",
    "source_branch": "main",
    "source_directory": "docs/",
}
