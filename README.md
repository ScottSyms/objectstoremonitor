# polarsquery

Count rows across Hive-partitioned Parquet data on S3-compatible storage. Uses parquet footer metadata (no column data read) for fast, efficient counting across 70k+ files.

## Usage

```
polarsquery [OPTIONS] <BUCKET> <PREFIX>
```

### Arguments

| Argument   | Description                                   |
|------------|-----------------------------------------------|
| `BUCKET`   | S3 bucket name                                |
| `PREFIX`   | Object key prefix (e.g. `dw/events/dt=2024/`) |

### Options

| Option                 | Default          | Description                            |
|------------------------|------------------|----------------------------------------|
| `-c`, `--config`       | `./config.toml`  | Path to TOML configuration file        |
| `-i`, `--interval`     | `600`            | Refresh interval in seconds            |
| `-j`, `--jobs`         | `64`             | Max concurrent S3 requests             |
| `-r`, `--region`       | `us-east-1`      | AWS region                             |
| `-h`, `--help`         |                  | Print help                             |

### Example

```
polarsquery my-bucket dw/events/dt=2025-01/ -i 300 -j 128
```

## Configuration

Create a `config.toml` (default path, overridable with `-c`):

```toml
endpoint = "fishbake:9000"
key_id = "qz5mjYcOvTgRIw6aJKgm"
secret = "uIDVBTY5eux1xgmiWqnLU6LfnjI1wYgCyrJuYggl"
url_style = "path"
use_ssl = false
```

| Field        | Description                                    |
|--------------|------------------------------------------------|
| `endpoint`   | S3-compatible endpoint (host:port)             |
| `key_id`     | Access key ID                                  |
| `secret`     | Secret access key                              |
| `url_style`  | `"path"` or `"virtual"`                        |
| `use_ssl`    | `true` or `false`                              |

## Dashboard

The ratatui TUI shows live progress:

```
┌─────────────── polarsquery ───────────────┐
│ Bucket: my-bucket  │  Prefix: dw/events/  │
├───────────────────────────────────────────┤
│ Cycle 3  [Counting]  Elapsed: 2m 34s      │
├───────────────────────────────────────────┤
│ ████████████░░░░░  54,321 / 72,010 (75.4%)│
│ Rows: 1,234,567,890  │  Rate: 12450 f/s   │
│ ETA: 1m 20s                               │
│ Errors: 0                                 │
├───────────────────────────────────────────┤
│ Press q to quit         Idle: 8m 14s      │
└───────────────────────────────────────────┘
```

Press `q` to exit.

## How it works

1. Lists all `.parquet` objects under the given prefix
2. Reads only the parquet footer metadata for each file (a few KB each — no column data is read)
3. Extracts the row count from the file metadata header
4. Processes files concurrently (bounded by `--jobs`)
5. Re-scans on the configured interval, cycling forever

## Building

```
cargo build --release
```

Requires Rust 1.75+.
