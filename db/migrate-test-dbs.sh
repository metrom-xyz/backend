cd metronome
diesel migration run --database-url=postgresql://user:password@127.0.0.1:55433/metronome
cd ../resolver
diesel migration run --database-url=postgresql://user:password@127.0.0.1:55434/resolver
