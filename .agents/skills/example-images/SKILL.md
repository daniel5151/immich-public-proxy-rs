---
name: example-images
description: How to obtain sample images for use in testing album upload / download.
---

[Lorem Picsum](https://picsum.photos/) provides random or specific images via URL parameters.

## Pre-downloaded Sample Images

100 sample images for testing live in `./resources/downloaded`. They aren't committed: if the folder is missing or empty, run `python3 ./scripts/download_images.py` (needs Pillow).

These images feature:
* **Randomized Dimensions**: Square, landscape, and portrait orientations.
* **Randomized Formats**: Both `.jpg` and `.webp` files.
* **Randomized EXIF Metadata**: Plausible metadata including camera models (Apple, Sony, Canon, Nikon, Google, Fujifilm), exposure settings (F-number, ISO, shutter speed), GPS locations (Paris, Tokyo, New York, Rome, Sydney, etc.), and original dates/times taken (ranging from January 2025 to June 2026).

These characteristics allow for highly realistic bulk upload, metadata extraction, and indexing tests.

To customize the images, edit that script and rerun it.

* * *

If these images are insufficient, you can also use curl to download more images.

## Basic Image Fetching

The simplest way to get an image is to specify the dimensions at the end of the base URL.

* Square Image: `https://picsum.photos/{size}`
    * *Example:* `https://picsum.photos/200` (Returns a 200x200 image)
* Rectangle Image: `https://picsum.photos/{width}/{height}`
    * *Example:* `https://picsum.photos/200/300` (Returns a 200px wide, 300px high image)

## Specific Images

If you need a consistent image across sessions, you can request it by its unique ID.

* By ID: `https://picsum.photos/id/{image_id}/{width}/{height}`
    * *Example:* `https://picsum.photos/id/237/200/300`

## File Formats

By default, the API returns a `.jpg`. You can force a specific format by adding the extension to the end of the URL path (before query parameters).

* WebP Format: `https://picsum.photos/200/300.webp`
* JPG Format: `https://picsum.photos/200/300.jpg`

## API Endpoints (Data)

If you need to programmatically retrieve lists or metadata, use these endpoints:

### List Images

Returns a JSON array of image objects including author, dimensions, and download URLs.
* Endpoint: `https://picsum.photos/v2/list`
* Pagination: `https://picsum.photos/v2/list?page=2&limit=100`

### Image Details

Get info about a specific image ID or seed.
* By ID: `https://picsum.photos/id/0/info`
* By Seed: `https://picsum.photos/seed/picsum/info`

