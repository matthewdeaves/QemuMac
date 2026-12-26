# qemumac: design of the Rust program

One binary, `qemumac`, replaces the four shell scripts and their libraries.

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
  `hfs` (parsing what hfsutils and HFS volumes say), `macroman` (the names on a
  Mac OS Standard disk). No files, no processes.
- `cli` parses the command line without touching anything; its `list` command
  reads the configs and the database.
- Outside world: `files`, `lock`, `inuse`, `proc` (other programs and
  signals), `hfsutils`, `fetch`, `pram`, `host` (the computer and the
  `QEMUMAC_*` variables), `catalog` (the database on disk) and `ui` (the
  terminal).
- The commands: `run`, `new`, `download`, `shared`, `install`, `doctor`.
  `main` picks one; `fail` is the one error type.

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
(removing a locked file lets two programs each lock "the" file). The lock only
keeps QemuMac's own starts apart; whether anything else has a disk is still asked
of `lsof`/`fuser`, loop devices, `hdiutil` and `~/.hcwd`, and "cannot tell" never
counts as free.

## Dependencies

| Crate | Why |
|---|---|
| `serde_json` | the software database (was `jq`) |
| `md-5` | download checksums (was `md5sum`/`md5`) |
| `sha2` | SHA-256 for what is fetched over plain http or ftp |
| `zip` (deflate only) | two zipped downloads (was `unzip`) |
| `libc` | system calls the standard library lacks: `flock`, signals, the terminal (`isatty`, `poll`, `read`), free space (`statvfs`), putting a file in place without overwriting (`renameat2`, `renamex_np`), the written parts of a sparse disk (`lseek`), mount owners (`getuid`, `getgid`) |

Versions are exact and `Cargo.lock` is in git. No async runtime and no argument
parsing crate. Downloads use the system `curl`: macOS ships it, the database has
`ftp://` addresses that the small Rust HTTP crates cannot fetch, and it keeps TLS
and certificates the job of the operating system. No small, trusted crate
writes HFS. A user needs: QEMU 8.2 or later, `curl`, `lsof` or `fuser`
(Linux), and for the shared disk `hfsutils` (macOS; Linux can do without).
`qemumac install` adds them.

## The road to the shared disk

`Shared::road` alone chooses it, and the open disk knows how its names are encoded.

1. macOS: `hfsutils`.
2. Linux, a Mac OS Standard disk (whole or partitioned) with `hfsutils` installed: `hfsutils` for `put`, `list` and `get`. No sudo, both forks read, Mac OS Roman names.
3. Linux otherwise (HFS+, or no `hfsutils`, as on Debian 13): a loop mount with sudo, which carries data forks only.
4. A disk you have mounted yourself is used as it is, and left mounted.
5. On every road: opened only when nothing else has it, released when the command ends.

## Which module replaces what

| Old | Modules in `src/` |
|---|---|
| `run-mac.sh` | `cli`, `run`, `new`, `qemu`, `pram` |
| `iso-downloader.sh` | `download`, `fetch`, `db` |
| `mount-shared.sh`, `lib/shared-disk.sh` | `shared`, `hfs` |
| `install-deps.sh` | `install` |
| `lib/vm-config.sh` | `config` |
| `lib/disk-lock.sh` | `lock`, `inuse` |
| `lib/common.sh` | `ui`, `fail`, `files`, `fetch`, `proc`, `host`, `inuse`, `catalog` |
| (new) | `doctor`; `main` only joins the others |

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
| disk_locks, lock_unwritable | locks: all tests. The scripts' own lock files never shipped, so the new program does not read them and their cases are dropped |
| shared_disk_locking, unknown_disk_state, host_mounted_shared_disk | locks: two_vms_do_not_share_the_shared_disk, a_disk_that_a_process_has_open_is_not_touched, a_disk_attached_to_a_loop_device_is_not_free, a_disk_whose_use_cannot_be_told_is_not_free, macos_attachments_count, fuser_answers_when_there_is_no_lsof |
| library_guards | locks: what_cannot_be_read_about_attachments_is_unknown, a_disk_another_way_of_spelling_it_is_the_same_disk; unit db: entries_that_could_write_elsewhere_are_refused |
| shared_disk_override | unit config: a_written_config_reads_back; shared: another_disk_is_named_in_the_printed_commands |
| mount_shared_commands, linux_mounting, mount_refusals, shared_disk_refusals, shared_disk_write_guard | shared: linux_mount_and_release, linux_a_disk_you_mounted_stays_mounted, linux_read_only_is_said_and_nothing_is_written, linux_what_is_mounted_there_must_be_this_disk, linux_a_busy_disk_is_refused_before_the_password, linux_a_disk_taken_while_the_password_was_asked_for, linux_failures_are_explained, hfs_mount_and_release, no_shared_disk_yet |
| unformatted_shared_disk | shared: a_blank_disk_is_the_only_one_to_be_initialised |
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
| install_old_qemu, installer_versions, installer_packages, installer_source_builds, installer_checks | install: all tests (among them fetching into a temporary folder), no_build_info_is_written_when_the_commit_cannot_be_read |
| helpers, md5_fallbacks | download: a_wrong_checksum_keeps_nothing; locks. The `md5sum`/`md5` fallbacks are dropped: MD5 is computed in the program |
| script_hygiene, shell_file_list, shellcheck, gnu_bsd_portability | Dropped with the scripts (`cargo fmt` and `clippy` replace them; CI still runs ShellCheck on `tests/ci/`) |

## The shell version's last faults

The councils' last round on the shell version, and what proves each gone. Faults
already covered by the design are listed with the test that shows it.

| Fault | What it was | Test (`tests/`) |
|---|---|---|
| E1.4 | A failed fetch blocks the next run | install: a_fetch_that_fails_or_is_interrupted_is_simply_run_again, an_earlier_source_folder_stays_until_the_new_one_has_arrived |
| E2.1 | An unreadable disk called unformatted | shared: a_disk_that_cannot_be_read_is_never_called_unformatted, a_disk_that_holds_something_else_is_not_to_be_initialised, a_blank_disk_is_the_only_one_to_be_initialised |
| E2.2 | The VM menu ran values in a config | unit config: what_a_shell_would_run_is_refused_with_file_and_line; start: settings_are_never_run_and_do_not_leak_between_vms, menus |
| E2.4 | A mount point with a space; a translated mount error | shared: linux_a_mount_point_with_a_space_is_recognised, linux_mount_is_asked_for_untranslated_messages |
| E2.5 | A disk size that fails after files were made | start: a_disk_size_that_cannot_be_made_is_named_and_leaves_nothing |
| E3.2 | Checks, tool list and download question written twice | One `require_volume`, one `HFS_TOOLS`, one `confirm_cd` |
| E3.4 | False and misplaced comments, stale page | `docs/vm-tiger3d.md` rewritten; the comments went with the scripts |
| E4.1 | Guards that could all be broken with every test passing | start: a_radeon_vm_says_what_each_system_can_do_about_it, a_radeon_vm_needs_every_firmware_file, menus (CD beside the disk, and booting from it); unit qemu: every_drive_is_given_exactly, powermac, powermac_options; shared: hfs_a_write_protected_disk_is_not_written_to, hfs_a_folder_of_that_name_is_in_the_way, hfs_each_step_of_a_replacement_can_fail_without_loss, hfs_never_replaces_without_being_told |
| E4.4 | One fixed wait covering ROM download and boot | `tests/ci/linux-integration.sh` waits for the QEMU process however long the ROM takes, then watches it stay up |
| P2.3 | The Linux menu offered the Radeon | commands: the_radeon_card_is_not_offered_on_linux |
| P3.1 | A failed `get` said it copied; a raw port error; a bare download failure | shared: linux_get_keeps_the_copy_when_the_release_fails, hfs_put_list_get (nothing was copied); start: a_taken_ssh_port_is_named_with_the_setting_before_any_disk; download: a_download_that_fails_or_is_interrupted_leaves_nothing |
| P3.3 | `--put` printed eight lines | shared: a_copy_onto_the_disk_says_one_or_two_lines |

A VM that the old script started while this program is installed holds no lock
this program knows (the released script locks nothing). Every start therefore
asks `lsof` or `fuser`, on both systems, and refuses when they cannot say
(naming the package to install, as `doctor` does):
locks: every_start_asks_who_has_the_hard_disk. Without root these tools see only
your own processes; QEMU's own image locking is the guard against another user's.
