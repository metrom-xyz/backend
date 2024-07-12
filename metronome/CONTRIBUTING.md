# Contributing

This file provides useful information on how to get the service up and running.

## Running the Service

> [!IMPORTANT] Ensure that no config file of yours is picked up by version
> control, as it might contain sensitive data. To avoid that, there is a
> `.gitignore` rule in place that ignores all files named `.config*` except for
> `.config.example.yaml`, but be extremely careful.

The service needs a Postgres database to operate properly. A
`docker-compose.yaml` file is present at the root of the workspace and can be
used to quickly bootstrap that.

The configuration of the service is done through a `yaml` config file. You can
see an example of how to set up that file by looking at the
`.config.example.yaml` file at the root of this package.

To run your own instance of the metronome service, simply duplicate that file,
rename it to `.config.yaml`, update it as you see fit, and run the service with
the following command:

```bash
CONFIG_PATH=./.config.yaml cargo run
```

The service uses the `tracing` library for logging with the env filter
activated, so you can optionally specify a `RUST_LOG` environment variable to
customize logging behavior.
