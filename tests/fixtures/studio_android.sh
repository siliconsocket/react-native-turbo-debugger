#!/bin/sh
# Disposable Android SDK / lsof recorder; never forwards to real tools.
set -eu
tool=${0##*/}
avds=$ANDROID_AVD_HOME
mode=
if [ -f "$HOME/mode" ]; then
    IFS= read -r mode < "$HOME/mode" || :
fi
mutating=no
case "$tool $*" in
    'emulator -avd '*|'avdmanager create '*|sdkmanager*' --install '*|adb*' emu kill') mutating=yes ;;
esac
input=-
if [ "$mutating" = yes ]; then
    input=
    IFS= read -r input || :
fi
tab=$(printf '\t')
record="$tool$tab$avds$tab$ANDROID_HOME$tab$mutating$tab$input"
for arg do record="$record$tab$arg"; done
printf '%s\n' "$record" >> "$HOME/calls.tsv"

installed='system-images;android-35;google_apis;arm64-v8a'
download='system-images;android-36;google_apis_playstore;arm64-v8a'
rootarg=--sdk_root=$ANDROID_HOME
case "$tool" in
    emulator)
        if [ "$#" -eq 1 ] && [ "$1" = '-list-avds' ]; then
            case "$mode" in
                duplicate) printf 'Pixel_Test\nPixel_Test\n' ;;
                bad-name) printf '../Pixel_Test\n' ;;
                *)
                    for index in "$avds"/*.ini; do
                        [ -f "$index" ] || continue
                        name=${index##*/}
                        printf '%s\n' "${name%.ini}"
                    done ;;
            esac
        elif [ "$#" -eq 2 ] && [ "$1" = '-avd' ] && { [ "$2" = 'Pixel_Test' ] || [ "$2" = 'Pixel_Z_Stopped' ]; }; then
            if [ "$mode" = hold ]; then exec /bin/sleep 5; fi
        else
            exit 2
        fi ;;
    sdkmanager)
        [ "$1" = "$rootarg" ]
        case "$2" in
            --list|--list_installed)
                [ "$#" -eq 2 ]
                if [ "$2" = --list ] && [ "$mode" = profile-removed-catalog-error ]; then
                    exit 2
                fi
                if [ "$mode" = bad-catalog ]; then
                    printf 'Warning: Failed to download any source lists!\n' >&2
                fi
                printf '[====] 100%% Computing updates...\rInstalled packages:\n'
                printf 'Path | Version | Description | Location\n'
                printf '%s | 1 | Google APIs ARM 64 v8a System Image | system-images/android-35/google_apis/arm64-v8a\n' "$installed"
                if [ "$mode" = family-images ]; then
                    printf 'system-images;android-35;google-tv;arm64-v8a | 1 | Google TV Image | system-images/android-35/google-tv/arm64-v8a\n'
                fi
                if [ -f "$HOME/downloaded" ]; then
                    printf '%s | 2 | Google Play ARM 64 v8a System Image | system-images/android-36/google_apis_playstore/arm64-v8a\n' "$download"
                fi
                if [ "$2" = --list ]; then
                    printf '\nAvailable Packages:\nPath | Version | Description\n'
                    printf '%s | 2 | Google APIs ARM 64 v8a System Image\n' "$installed"
                    printf '%s | 2 | Google Play ARM 64 v8a System Image\n' "$download"
                    if [ "$mode" = ambiguous-image ]; then
                        printf '%s | 3 | Duplicate definition\n' "$download"
                    fi
                    printf 'platform-tools | 35.0.2 | Android SDK Platform-Tools\n'
                    printf '\nAvailable Updates:\n%s | 1 | 2\n' "$installed"
                fi ;;
            --install)
                [ "$#" -eq 3 ] && [ "$3" = "$download" ]
                if [ "$mode" = license ]; then
                    # sdkmanager can exit zero without installing a package.
                    printf 'Warning: License for package not accepted.\n' >&2
                else
                    : > "$HOME/downloaded"
                fi ;;
            *) exit 2 ;;
        esac ;;
    avdmanager)
        if [ "$#" -eq 2 ] && [ "$1" = list ] && [ "$2" = device ]; then
            diagnostic="Error: Missing devices.xml in the fixture system image"
            case "$mode" in
                profile-stdout-diagnostic) printf '%s\n' "$diagnostic" ;;
                profile-stderr-diagnostic|profile-list-failed) printf '%s\n' "$diagnostic" >&2 ;;
                profile-cap|profile-over-cap)
                    (
                        /bin/dd if=/dev/zero bs=65536 count=16 >&2 2>/dev/null
                        if [ "$mode" = profile-over-cap ]; then printf 'x' >&2; fi
                    ) &
                    writer=$!
                    /bin/dd if=/dev/zero bs=65536 count=16 2>/dev/null
                    wait "$writer"
                    exit 0 ;;
                profile-stderr-held)
                    exec 1>&-
                    (
                        exec 3>"$HOME/profile_stderr_witness"
                        printf 'x' >&3
                        exec /bin/sleep 30
                    ) &
                    printf '%s\n' "$$" > "$HOME/profile_leader_pid"
                    exit 0 ;;
            esac
            printf 'Available devices definitions:\nid: 0 or "pixel_8"\n    Name: Pixel 8\n    OEM : Google\n'
            case "$mode" in
                profile-removed|profile-removed-catalog-error) ;;
                *) printf '%s\n' '---------' 'id: 1 or "Nexus 10"' '    Name: Nexus 10' '    OEM : Google' ;;
            esac
            printf '%s\n' '---------' 'id: 2 or "tv_1080p"' '    Name: Android TV (1080p)' '    OEM : Google' '    Tag : android-tv'
            if [ "$mode" = profile-list-failed ]; then exit 2; fi
        elif [ "$#" -eq 10 ] && [ "$1" = create ] && [ "$2" = avd ] &&
             [ "$3" = --name ] && [ "$4" = New_Pixel ] && [ "$5" = --package ] &&
             [ "$6" = "$installed" ] && [ "$7" = --device ] && [ "$8" = 'Nexus 10' ] &&
             [ "$9" = --path ] && [ "${10}" = "$avds/New_Pixel.avd" ]; then
            if [ "$mode" != false-create ]; then
                /bin/mkdir "${10}"
                printf 'image.sysdir.1=system-images/android-35/google_apis/arm64-v8a/\n' > "${10}/config.ini"
                printf 'path=%s\n' "${10}" > "$avds/New_Pixel.ini"
            fi
        else
            exit 2
        fi ;;
    lsof)
        if [ "$*" = '-nP -a -iTCP:5554 -sTCP:LISTEN -Fp' ]; then
            IFS= read -r pid < "$HOME/console_pid" || :
            printf 'p%s\nf3\n' "$pid"
            if [ "$mode" = duplicate-listener ]; then
                printf 'p%s\nf4\n' "$((pid + 1))"
            fi
        elif [ "$*" = record-and-stall ]; then
            printf '%s\n' "$$" > "$HOME/stall_pid"
            exec /bin/sleep 30
        elif [ "$*" = overflow ]; then
            exec /bin/dd if=/dev/zero bs=1048576 count=3
        else
            exit 2
        fi ;;
    adb)
        case "$*" in
            '-s emulator-5554 emu avd name')
                if [ "$mode" = rebind ]; then
                    set -- "$avds"/running/pid_*.ini
                    [ "$#" -eq 1 ]
                    /usr/bin/sed 's/port.serial=5554/port.serial=5556/' "$1" > "$avds/rebound"
                    /bin/mv "$avds/rebound" "$1"
                fi
                case "$mode" in
                    foreign-console) printf 'Not_Pixel\nOK\n' ;;
                    *) printf 'Pixel_Test\nOK\n' ;;
                esac
                if [ "$mode" = adb-stderr ]; then printf 'unexpected console diagnostic\n' >&2; fi ;;
            '-s emulator-5554 emu kill')
                case "$mode" in
                    kill-ko) printf 'KO: authentication required\n' ;;
                    record-state)
                        /bin/rm "$avds"/running/pid_*.ini
                        printf 'OK: killing emulator, bye bye\n' ;;
                    *) printf 'OK: killing emulator, bye bye\n' ;;
                esac ;;
            *) exit 2 ;;
        esac ;;
    *) exit 2 ;;
esac
