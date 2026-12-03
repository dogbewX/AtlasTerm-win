# AtlasTerm shell integration for fish (spec 27).
if status is-interactive; and not set -q ATLASTERM_SHELL_INTEGRATION
    set -gx ATLASTERM_SHELL_INTEGRATION 1

    function __atlasterm_b64
        printf '%s' $argv[1] | command base64 | command tr -d '\r\n'
    end

    function __atlasterm_osc7 --on-variable PWD
        printf '\e]7;file://%s%s\e\\\\' (hostname) (string escape --style=url -- $PWD)
    end

    function __atlasterm_prompt --on-event fish_prompt
        printf '\e]133;A\e\\\\'
        if not functions -q __atlasterm_user_prompt; and functions -q fish_prompt
            functions -c fish_prompt __atlasterm_user_prompt
            function fish_prompt
                __atlasterm_user_prompt
                printf '\e]133;B\e\\\\'
            end
        end
    end

    function __atlasterm_preexec --on-event fish_preexec
        set -l cmd "$argv[1]"
        if string match -q -- ' *' "$cmd"
            set cmd ''
        end
        printf '\e]9133;cmd=%s:cwd=%s\e\\\\' (__atlasterm_b64 "$cmd") (__atlasterm_b64 "$PWD")
        printf '\e]133;C\e\\\\'
        set -g __atlasterm_running 1
    end

    function __atlasterm_postexec --on-event fish_postexec
        set -l ret $status
        if set -q __atlasterm_running
            printf '\e]133;D;%s\e\\\\' $ret
            set -e __atlasterm_running
        end
    end

    __atlasterm_osc7
end
