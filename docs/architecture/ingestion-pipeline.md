# Document Ingestion Pipeline

> Status: **M0 draft for approval** · Research: [semantic-ai-research §7](../research/semantic-ai-research.md), licences: [licensing-review](../research/licensing-review.md)

## 1. Flow

```mermaid
flowchart LR
  F[File added to vault / clipped / imported] --> K[Detect kind: extension + magic bytes]
  K --> G[Guards: size, page, zip-ratio, time limits]
  G --> X[Extractor]
  X --> E[(extracted: text + structure, per page/slide/sheet)]
  E --> C[Chunker: structure-aware]
  C --> I[Index: FTS5 + embeddings → Qdrant]
  E --> S[Optional: source note suggestion — title, outline, summary]
```

Rules (brief §7):
1. The **original file is preserved** untouched in the vault (canonical, synced).
2. Extracted text and structure are **derived** (T4) and keyed by `content_hash + extractor + extractor_version`, so a better extractor triggers incremental re-extraction.
3. Citations reference **page / slide / sheet+range / heading**, never a fake line number.
4. A "source note" (`type: resource`, `source: [[file.pdf]]`) is *suggested*, not auto-created. The user can keep notes about the document there.

## 2. Extractor trait

```rust
pub trait Extractor: Send + Sync {
    fn id(&self) -> &'static str;           // "pdf-pdfium"
    fn version(&self) -> u32;
    fn accepts(&self, kind: &DocKind) -> bool;
    fn extract(&self, bytes: &[u8], limits: &Limits) -> Result<Extracted>;  // pages/sections + metadata
}
```
New formats = new extractor; the pipeline does not change.

## 3. Format plan

| Format | Library (licence) | Milestone | Notes |
|---|---|---|---|
| Markdown / TXT | comrak (BSD-2) | M1 | |
| PDF (text layer) | `pdfium-render` + bundled PDFium binary (Apache/BSD); evaluate pure-Rust `pdf_oxide` | M6 | Page-level citations; outline → headings. **Avoid MuPDF (AGPL).** |
| DOCX | `zip` + `quick-xml` (own mapper) | M6 | Headings/lists/tables → Markdown-like structure |
| PPTX | `zip` + `quick-xml` | M6 | Per-slide text + speaker notes |
| XLSX | `calamine` (MIT) | M6 | Per sheet; tables serialised as Markdown tables, chunked by row blocks |
| HTML / web clip | `dom_smoothie` (readability) + `htmd` (HTML→MD) | M6 | Saved as a Markdown note with `source:` URL; original HTML optional. **Avoid the GPL `html2md` crate.** |
| Images / scanned PDFs (OCR) | `ocrs` (code MIT/Apache; **model weights CC-BY-SA**, needs an attribution notice) or Tesseract (Apache) via system install; vision-LLM OCR opt-in | M6 groundwork, M7+ | OCR text is marked `source_kind: ocr` (lower trust) |
| Audio | `whisper-rs` (whisper.cpp, MIT) | Post-M7 | Transcript note with timestamps → citations by time range |

No Python sidecar for the MVP. Docling/MarkItDown-class converters may be offered later as an **optional external tool** if complex PDFs (tables, multi-column) need it, if the eval shows a gap.

## 4. Safety
- Run extractors on a blocking pool with per-file **time and memory limits**; crash isolation via `catch_unwind`, or a child process for PDFium if it proves unstable.
- Zip-bomb guards (DOCX/XLSX/PPTX): cap on uncompressed size and entry count.
- Extracted content is **untrusted data** for AI (see ai-architecture §8). Hidden text and white-on-white tricks are kept in the index but flagged in source metadata where detectable.
- No macros, embedded scripts or external references are ever executed or fetched.
