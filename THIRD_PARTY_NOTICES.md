# Third-party notices

The `layout.json` / `manifest.json` update logic is derived from
[MSFSLayoutGenerator](https://github.com/HughesMDflyer4/MSFSLayoutGenerator),
copyright (c) 2020 HughesMDflyer4, used under the MIT License.

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to inclusion of the copyright and permission notice.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

---

## World Magnetic Model High Resolution 2025 (WMMHR-2025)

The geomagnetic coefficient file [`src/ifly/geomag/magcof/WMMHR.COF`](src/ifly/geomag/magcof/WMMHR.COF)
(model `WMMHR-2025`, epoch `2025.0`, released `11/13/2024`) uses coefficients from the
World Magnetic Model High Resolution jointly produced by the U.S. National Oceanic and
Atmospheric Administration's National Centers for Environmental Information (NOAA/NCEI)
and the British Geological Survey (BGS).

As a work of the United States Government (17 U.S.C. § 105), the official model
coefficients are in the public domain and not subject to copyright protection in the
United States.

---

## SQLite (bundled via `rusqlite`)

This project enables the `bundled` feature on `rusqlite` in [`Cargo.toml`](Cargo.toml),
compiling and statically linking the upstream SQLite C library into the binary.
SQLite is dedicated to the [Public Domain](https://www.sqlite.org/copyright.html) by its
authors.

---

## Rust Crate Dependencies

All direct and transitive Rust crate dependencies and their resolved versions are declared
and pinned in [`Cargo.toml`](Cargo.toml) and [`Cargo.lock`](Cargo.lock) (including the
Windows-only build dependency `winresource` used by [`build.rs`](build.rs) to embed
`icon.ico`).

