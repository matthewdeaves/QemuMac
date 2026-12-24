#!/usr/bin/env bash
#
# One QemuMac script at a time per disk. Sourced by lib/common.sh.
#
# A lock entry is a small file beside the disk, <disk>.lock.<pid>-<random>,
# holding the computer's name, what tells that process from a later one with
# the same number, and "held" once the lock is taken. run-mac.sh replaces
# itself with QEMU, so its entry lasts as long as QEMU does.
#
# Taking the lock: write your own entry, then look at all the others. You have
# it only when a look made after your entry existed finds no live one, so of two
# processes at least the later one sees the earlier. Among processes that are
# all still trying, the lowest name waits and the rest give up.
#
# An entry is stale when its process is gone, or its number now belongs to
# another process. Removing a stale entry cannot take anyone's lock away: no
# two processes ever use one name. Anything that cannot be told is "held".

LOCK_WHY=""

# A process's start, in a form that does not change while it lives. Prints
# nothing when it cannot be read.
process_identity() {
    local stat boot fields
    if [[ -e /proc/sys/kernel/random/boot_id ]]; then
        IFS= read -r boot < /proc/sys/kernel/random/boot_id || return 0
        { IFS= read -r stat < "/proc/$1/stat"; } 2>/dev/null || return 0
        # The name in brackets may hold spaces; the start time is the 20th
        # field after it.
        read -r -a fields <<< "${stat##*) }"
        [[ -z "${fields[19]:-}" ]] || printf '%s %s\n' "$boot" "${fields[19]}"
    else
        TZ=UTC0 LC_ALL=C ps -o lstart= -p "$1" 2>/dev/null || true
    fi
}

# True unless the process is certainly gone. kill cannot signal other users'
# processes, so it alone does not say.
process_alive() {
    kill -0 "$1" 2>/dev/null && return 0
    [[ -e "/proc/$1" ]] && return 0
    if command_exists ps; then
        ps -p "$1" >/dev/null 2>&1
    else
        [[ ! -d /proc/self ]]
    fi
}

# lock_entry_state <entry> <pid>: sets ENTRY_STATE to stale, trying or held.
lock_entry_state() {
    local host="" identity="" mark="" now
    ENTRY_STATE=held
    {
        IFS= read -r host
        IFS= read -r identity
        IFS= read -r mark
    } 2>/dev/null < "$1" || true
    if [[ -z "$host" ]]; then
        [[ -e "$1" ]] || ENTRY_STATE=stale
        return 0
    fi
    # Its processes cannot be seen from here.
    [[ "$host" == "$(uname -n)" ]] || return 0
    if ! process_alive "$2"; then
        ENTRY_STATE=stale
        return 0
    fi
    now=$(process_identity "$2")
    if [[ -n "$identity" && -n "$now" && "$identity" != "$now" ]]; then
        ENTRY_STATE=stale
    elif [[ "$mark" != held ]]; then
        ENTRY_STATE=trying
    fi
}

# The file a chain of symbolic links ends at, so that all its names share a lock.
link_target() {
    local path="$1" target n=0
    while [[ -L "$path" && $n -lt 40 ]]; do
        target=$(readlink "$path") || break
        case "$target" in
            /*) path=$target ;;
            *) path="$(dirname "$path")/${target}" ;;
        esac
        n=$((n + 1))
    done
    printf '%s\n' "$path"
}

# look_for_holders <disk> <my entry>: 0 nobody else, 1 someone has the lock or
# goes first, 3 others are trying and will give up.
look_for_holders() {
    local disk="$1" mine="$2" dir entry base owner pid status=0
    dir=$(dirname "$disk")
    for entry in "$dir"/*.lock.* "$dir"/.*.lock.*; do
        base=${entry%.lock.*}
        owner=${entry##*.lock.}
        [[ "$owner" =~ ^[0-9]+-[0-9]+$ && -f "$entry" ]] || continue
        # -ef: another spelling of the same disk.
        [[ "$base" == "$disk" || "$base" -ef "$disk" ]] || continue
        pid=${owner%-*}
        [[ "$pid" != "$$" ]] || continue
        # The script that started this one may already hold it.
        [[ "$pid" != "$PPID" || "${QEMUMAC_LOCK_PARENT:-}" != "$PPID" ]] || continue
        lock_entry_state "$entry" "$pid"
        case "$ENTRY_STATE" in
            stale) rm -f "$entry"; continue ;;
            trying)
                if [[ "$owner" > "${mine##*.lock.}" ]]; then
                    status=3
                    continue
                fi ;;
        esac
        LOCK_WHY="Process ${pid} has it (lock file ${entry}). If you are sure nothing is using the disk, delete that file."
        return 1
    done
    return $status
}

# lock_disk <disk>: 0 the lock is yours until this process ends or unlocks it,
# 1 another has it, 2 cannot tell. LOCK_WHY says which and what to do.
lock_disk() {
    local disk dir mine new status tries=0
    disk=$(link_target "$1")
    dir=$(dirname "$disk")
    LOCK_WHY="Cannot write a lock file in ${dir}."
    [[ -d "$dir" ]] || mkdir -p "$dir" 2>/dev/null || return 2
    mine="${disk}.lock.$$-${RANDOM}"
    new="${disk}.lock-new.$$"
    arm_cleanup
    CLEANUP_PATHS+=("$mine" "$new")
    # Made whole, then given its name: nobody reads half an entry.
    { printf '%s\n%s\n' "$(uname -n)" "$(process_identity $$)" > "$new" && mv "$new" "$mine"; } 2>/dev/null \
        || return 2
    while true; do
        look_for_holders "$disk" "$mine"
        status=$?
        [[ $status -eq 3 && $tries -lt 100 ]] || break
        tries=$((tries + 1))
        sleep 0.1
    done
    if [[ $status -ne 0 ]]; then
        [[ $status -eq 1 ]] || LOCK_WHY="Others are trying to open it at the same time. Try again."
        rm -f "$mine"
        return 1
    fi
    # Appended, not renamed over: the name never leaves the folder.
    { printf 'held\n' >> "$mine"; } 2>/dev/null || { rm -f "$mine"; return 2; }
    # shellcheck disable=SC2034  # read by the caller
    LOCK_WHY=""
}

# Give back a lock of this process before it ends.
unlock_disk() {
    local disk entry
    disk=$(link_target "$1")
    for entry in "$disk".lock."$$"-*; do
        rm -f "$entry"
    done
}
