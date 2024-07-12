# Contributing

This file details useful information on how to get the service up and running.

## Running the service

> [!IMPORTANT]  
> Make sure no config file of yours gets picked up by version control, as it
> might contain sensitive data. To avoid that there's a `.gitignore` rule in
> places that ignores all files named `.config*` except for
> `.config.example.yaml`, but be extremely careful.

The service needs a Postgres database to operate properly. A
`docker-compose.yaml` file is present at the root of the workspace and can be
used to quickly bootstrap that.

The configuration of the service is done through a `yaml` config file. You can
see a documented example of how to have that file ready yourself by having a
look at the `.config.example.yaml` file at the root of this package.

In order to run your own instance of the metronome service simply duplicate that
file, rename it to `.config.yaml` and run the service with the following
command:

```bash
CONFIG_PATH=./.config.yaml cargo run
```

The service uses the `tracing` library for logging with the env filter
activated, so you can optionally specify a `RUST_LOG` env to decide how to treat
logging.
