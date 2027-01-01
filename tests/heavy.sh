#!/bin/bash
# run a command under the shared heavy-job lock
exec python3 -c "import fcntl,subprocess,sys;f=open('/tmp/pgq-heavy.lock','w');fcntl.flock(f,fcntl.LOCK_EX);sys.exit(subprocess.call(sys.argv[1:]))" "$@"
