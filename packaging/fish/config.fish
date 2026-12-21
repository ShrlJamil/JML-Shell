# JML Shell's fish configuration.

if status is-interactive
    # No greeting
    set fish_greeting

    # Starship prompt
    command -q starship; and starship init fish | source

    # Aliases
    alias pamcan pacman
    alias ls 'eza --icons'
    alias clear "printf '\033[2J\033[3J\033[1;1H'"
end

# Smarter cd
command -q zoxide; and zoxide init fish | source

fish_add_path ~/.local/bin
