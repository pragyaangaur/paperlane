#!/bin/sh
# Test-only executables for the offline worker contract. PATH contains no
# installed tools. File operations use local cat, mkdir and grep.
set -eu
mode=
if [ -f mode ]; then
    mode=$(/bin/cat mode)
fi
case "$0" in
    */git)
        case "$1" in
            clone)
                /bin/mkdir -p "$6"
                printf '%s\n' test-lean > "$6/lean-toolchain"
                printf '%s\n' '[[lean_lib]]' 'name="Fixture"' > "$6/lakefile.toml"
                printf '%s\n' 'theorem proof : True := by trivial' > "$6/Fixture.lean"
                ;;
            rev-parse) printf '%s\n' aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa ;;
            checkout) printf edition > SHA256SUMS ;;
            init|fetch) ;;
            *) exit 4 ;;
        esac
        ;;
    */elan) [ "$*" = "toolchain install test-lean" ] ;;
    */lake)
        case "$*" in
            build) ;;
            "build Fixture")
                case "$mode" in
                    empty) exit 0 ;;
                    failure) echo 'error: Fixture.lean:1:1: bad import'; exit 1 ;;
                    gap) echo "Fixture.lean:1:1: declaration uses 'sorry'" ;;
                esac
                /bin/mkdir -p .lake/build/lib/lean
                echo fixture > .lake/build/lib/lean/Fixture.olean
                ;;
            fixture)
                /bin/mkdir -p objects
                if [ "$mode" != missing ]; then
                    echo fixture > objects/Fixture.olean
                fi
                ;;
            "env printenv LEAN_PATH") echo /fixture ;;
            *leanchecker*)
                case "$mode" in
                    no-checker) echo 'error: toolchain does not have the binary leanchecker'; exit 1 ;;
                    replay-error) exit 2 ;;
                esac
                ;;
            *"lean .paperlane_axioms.lean")
                if [ "$mode" = old ]; then
                    if /usr/bin/grep -q collectAxioms .paperlane_axioms.lean; then
                        echo "unknown identifier 'collectAxioms'"
                        exit 1
                    fi
                    echo 'PAPERLANE_THEOREMS 1'
                    exit 0
                fi
                echo 'PAPERLANE_THEOREMS 1'
                echo 'PAPERLANE_DECLS 1 0 0 0'
                echo 'PAPERLANE_THEOREM_TOTAL 1'
                echo 'PAPERLANE_THEOREM_ROW {"name":"proof","statement":"True","axioms":[]}'
                echo 'PAPERLANE_THEOREM_DONE'
                ;;
            *) exit 5 ;;
        esac
        ;;
    *) exit 6 ;;
esac
