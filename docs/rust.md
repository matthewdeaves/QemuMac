# qemumac: design of the Rust program

One binary, `qemumac`, replaces the four shell scripts and their libraries.

## Commands

| Old | New |
|---|---|
| `./run-mac.sh` | `./qemumac` (or `./qemumac run`) |
| `./run-mac.sh -c NAME [--iso F] [--boot-from-cd] [-y]` | `./qemumac run NAME [--iso F] [--boot-from-cd] [-y]` |
| `./run-mac.sh --create-config NAME [--arch ...]` | `./qemumac new NAME [--arch ...]` |
| `./iso-downloader.sh` | `./qemumac download` |
| `./iso-downloader.sh --list` | `./qemumac list software` |
| `./iso-downloader.sh --get KEY` | `./qemumac download KEY` |
| `./mount-shared.sh` | `./qemumac shared mount` |
| `./mount-shared.sh -u` | `./qemumac shared release` |
| `./mount-shared.sh --list / --put F / --get N` | `./qemumac shared list / put F / get N` |
| `SHARED_DISK=x ./mount-shared.sh` | `./qemumac shared mount --disk x` (the variable still works) |
| `./install-deps.sh` | `./qemumac install` |
| (none) | `./qemumac list`, `./qemumac doctor` |

No shims named like the old scripts are kept. A shim could only work after the
binary has been fetched, so it would save one line of typing and keep the shell
the rewrite removes. The table is in the README instead.

## The QemuMac folder

Configs, disks, downloads and `qemu-install/` are found as before, relative to
one folder: `QEMUMAC_HOME` if set; else the folder of the binary (a build in a
checkout uses the checkout, a binary in a `bin` folder uses `~/QemuMac`). The
current directory is never consulted.

The software database, the Radeon firmware and the shipped VM configs are built
into the binary, so one downloaded file is enough. Files on disk take precedence
and are never overwritten; the shipped VMs are written only when there is no
`vms/` folder yet.

## Layers

- Pure: `config` (parser, settings, writer), `db`, `qemu` (command line),
  `hfs` (parsing what hfsutils and HFS volumes say), `cli`. No files, no
  processes.
- Outside world: `files`, `lock`, `inuse`, `fetch`, `shared`, `install`,
  `doctor`, `run`.

## Config files

The same `NAME="value"` files, read by a parser that runs nothing. It takes
double quotes, single quotes, backslash escapes, `export`, a trailing `;` or
comment, and the only expansions are `$HOME`, `${HOME}` and a leading `~/`.
Anything else is refused with the file and line.

## Locks

`flock` on `<disk>.qemumac.lock`, beside the file the disk path resolves to. The
descriptor stays open across `exec`, so the lock lasts exactly as long as QEMU
and the kernel drops it however QEMU ends. The lock is on a separate file, not
on the image: on macOS `flock` and the `fcntl` locks QEMU puts on an image are
one mechanism and would refuse each other. The lock file is never removed
(removing a locked file lets two programs each lock "the" file). Entries left by
a VM that the shell version started (`<disk>.lock.<pid>-<random>`) are still
honoured. The lock only keeps QemuMac's own starts apart; whether anything else
has a disk is still asked of `lsof`/`fuser`, loop devices, `hdiutil` and
`~/.hcwd`, and "cannot tell" never counts as free.

## Dependencies

| Crate | Why |
|---|---|
| `serde_json` | the software database (was `jq`) |
| `md-5` | download checksums (was `md5sum`/`md5`) |
| `zip` (deflate only) | two zipped downloads (was `unzip`) |
| `libc` | `flock`, `isatty`, signals |

Versions are exact and `Cargo.lock` is in git. No async runtime and no argument
parsing crate. Downloads use the system `curl`: macOS ships it, the database has
`ftp://` addresses that the small Rust HTTP crates cannot fetch, and it keeps TLS
and certificates the job of the operating system. HFS disks stay with
`hfsutils` (macOS) and the kernel's mount (Linux); no small, trusted crate
writes HFS. A user needs: QEMU 8.2 or later, `curl`, `lsof` or `fuser`
(Linux), and `hfsutils` (macOS, for the shared disk). `qemumac install` adds
them.

## Where the old tests went

`tests/run-tests.sh` had 601 assertions in the groups below. They tested behaviour
of the scripts; the same behaviour is now tested in Rust. "unit x" is
`tests/unit/x.rs`, other names are files in `tests/`.

| Old group (`test_` omitted) | Now, or why dropped |
|---|---|
| m68k_args, ppc_args | unit qemu: quadra, quadra_with_cd_and_without_shared_disk, powermac, powermac_options; start: a_quadra_starts, a_powermac_starts_without_rom_or_pram |
| device_args_are_single_words | unit qemu (arguments are compared one by one); the shell's word splitting no longer exists |
| display_options, cross_platform_branches | unit qemu: display; start: macos_display_and_audio |
| audio_backend | unit qemu: powermac_options, what_probes_say; start: macos_display_and_audio, nothing_is_made_when_a_check_fails |
| radeon_gpu | unit qemu: radeon, powermac, powermac_options; start: radeon_firmware_is_written_and_left_alone; commands: the_shipped_radeon_firmware_is_what_its_list_says |
| radeon_refused | unit config: what_qemu_would_refuse_later_is_refused_first, bad_values_are_refused; start: nothing_is_made_when_a_check_fails |
| local_qemu | start: a_local_build_is_preferred |
| qemu_version_floor | unit qemu: what_probes_say; start: nothing_is_made_when_a_check_fails, the_oldest_version_starts_and_an_unreadable_one_does_not_block |
| pram_boot_patch | src/pram.rs: boot_device_bytes; start: a_quadra_starts, something_that_is_not_a_pram_file_is_not_patched, a_pram_that_cannot_be_written_leaves_no_disk |
| arch_validation, minimal_config, shipped_configs | unit config: arch_and_hard_disk_are_required, defaults_fill_what_is_not_said, shipped_configs_load |
| config_lines, settings_do_not_leak | unit config: quoting_is_read_as_a_shell_reads_one_assignment, what_a_shell_would_run_is_refused_with_file_and_line, unknown_settings_and_windows_lines_are_refused; start: settings_are_never_run_and_do_not_leak_between_vms |
| machine_limits, bad_settings_leave_nothing, no_disk_before_validation | unit config: bad_values_are_refused, what_qemu_would_refuse_later_is_refused_first; start: nothing_is_made_when_a_check_fails |
| nothing_left_after_failure | start: a_disk_qemu_img_cannot_make_leaves_nothing, a_pram_that_cannot_be_written_leaves_no_disk, ctrl_c_while_a_disk_is_made_leaves_none |
| first_run_is_retryable, blank_disk_gets_installer, explicit_iso_beats_default_installer | start: a_first_run_downloads_the_default_installer_and_boots_it, an_iso_named_wins_over_the_default_installer, a_disk_qemu_img_will_not_report_on_counts_as_used, booting_from_the_cd |
| first_boot_help, first_boot_help_per_installer | start: first_boot_help_for_each_installer, without_an_installer_the_command_to_use_is_printed |
| printed_commands | start: a_printed_command_works_as_printed, a_missing_qemu_says_how_to_get_one; shared: another_disk_is_named_in_the_printed_commands. Other printed commands are now asserted as text, not run |
| run_from_another_folder | start: a_vm_is_named_by_name_or_by_file_from_where_you_are |
| already_running | locks: a_running_vm_is_not_started_again_and_the_lock_ends_with_it; start: a_socket_left_by_an_earlier_run_is_removed_and_nothing_else |
| disk_locks, lock_unwritable | locks: all tests. A shell start "still trying" is now simply believed while its process lives (one refusal more, never one fewer) |
| shared_disk_locking, unknown_disk_state, host_mounted_shared_disk | locks: two_vms_do_not_share_the_shared_disk, a_disk_that_a_process_has_open_is_not_touched, a_disk_attached_to_a_loop_device_is_not_free, a_disk_whose_use_cannot_be_told_is_not_free, macos_attachments_count, fuser_answers_when_there_is_no_lsof |
| library_guards | locks: what_cannot_be_read_about_attachments_is_unknown, another_disks_shell_lock_is_not_this_ones, a_vm_the_shell_version_started_keeps_its_disk, what_an_ended_shell_start_left_is_cleared, a_disk_another_way_of_spelling_it_is_the_same_disk; unit db: entries_that_could_write_elsewhere_are_refused |
| shared_disk_override | unit config: a_written_config_reads_back; shared: another_disk_is_named_in_the_printed_commands |
| mount_shared_commands, linux_mounting, mount_refusals, shared_disk_refusals, shared_disk_write_guard | shared: linux_mount_and_release, linux_a_disk_you_mounted_stays_mounted, linux_read_only_is_said_and_nothing_is_written, linux_what_is_mounted_there_must_be_this_disk, linux_a_busy_disk_is_refused_before_the_password, linux_a_disk_taken_while_the_password_was_asked_for, linux_failures_are_explained, hfs_mount_and_release, no_shared_disk_yet |
| unformatted_shared_disk | shared: an_unformatted_disk_is_named_as_such |
| put_and_get, shared_delivery_linux | shared: linux_put_and_get_mount_and_release_by_themselves, linux_failures_are_explained; unit hfs: names_the_shared_disk_takes |
| hfs_put_and_get, hfs_never_releases_yours, hfs_disks_left_alone, hfs_downloader | shared: hfs_put_list_get, hfs_never_replaces_without_being_told, hfs_names_that_are_patterns_or_options, hfs_what_is_refused, hfs_full_disk_keeps_the_old_file_and_leaves_no_half, hfs_volumes_of_yours_are_left_alone; unit hfs |
| failing_tools | shared: hfs_each_step_of_a_replacement_can_fail_without_loss; locks: fuser_answers_when_there_is_no_lsof |
| disks_are_not_overwritten, checks_again_after_download, changes_during_download | locks: twenty_first_starts_at_once_make_one_disk; start: a_disk_that_appears_during_the_download_is_not_used_as_new, a_disk_written_or_opened_during_the_download_stops_the_start, ctrl_c_while_a_disk_is_made_leaves_none |
| files_guards, refusals_and_messages | start: something_that_is_not_a_pram_file_is_not_patched, a_config_may_not_point_two_things_at_one_file, a_socket_left_by_an_earlier_run_is_removed_and_nothing_else, a_disk_qemu_img_cannot_make_leaves_nothing; commands: new_refuses_before_making_anything, new_makes_a_config_and_no_disk |
| download_verification, download_extraction_failures, downloader_guards, downloader_flags, downloader_again, shared_disk_checked_first | download: all tests |
| database_integrity, database_fields, database_url_check, broken_custom_database | unit db; download: what_cannot_be_downloaded; commands: the_url_check_fails_only_for_a_gone_address (the CI script itself is unchanged) |
| create_config, config_contents | commands: new_makes_a_config_and_no_disk, new_from_the_menus_has_a_way_back, new_refuses_before_making_anything, a_new_config_holds_what_its_machine_has |
| menus, help_and_noninteractive, unknown_options | unit cli; commands: help_and_mistakes, a_closed_pipe_is_not_a_fault, list_says_which_config_is_broken; start: menus; download: menus; install: nothing_happens_when_the_answer_is_no_one. Menu entries are chosen by number, so a name that begins with "Back" cannot be mistaken for it |
| missing_tools | start: a_missing_qemu_says_how_to_get_one; install: homebrew_is_asked_for_when_missing; commands: doctor_reports_and_changes_nothing. The `jq` and `unzip` checks went with those tools |
| install_old_qemu, installer_versions, installer_packages, installer_source_builds, installer_checks | install: all tests. Not covered: refusing to write `BUILD_INFO` when the commit cannot be read |
| helpers, md5_fallbacks | download: a_wrong_checksum_keeps_nothing; locks. The `md5sum`/`md5` fallbacks are dropped: MD5 is computed in the program |
| script_hygiene, shell_file_list, shellcheck, gnu_bsd_portability | Dropped with the scripts (`cargo fmt` and `clippy` replace them; CI still runs ShellCheck on `tests/ci/`) |
