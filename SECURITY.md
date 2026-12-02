# Security Policy

## Supported versions

`mdr` is pre-1.0. Only the latest published release receives security fixes.

## Reporting a vulnerability

Please do not open a public issue for a security problem. Use GitHub's private
vulnerability reporting:

<https://github.com/sjtwc/mdr/security/advisories/new>

Include:

- affected version (`mdr --version`),
- terminal and OS,
- a minimal Markdown file or URL that reproduces the issue,
- the expected and actual behavior.

## Scope

Security-sensitive areas include:

- terminal escape-sequence injection from Markdown, links, or image metadata;
- remote image fetching, redirects, size limits, and content-type validation;
- SVG and Mermaid processing;
- path resolution for local images;
- denial of service through huge images, documents, or tables;
- unsafe handling of untrusted filenames or URLs.

## Response

This is a small project. Reports are acknowledged as soon as possible, typically
within a few days. Please allow time for a fix and release before public disclosure.
