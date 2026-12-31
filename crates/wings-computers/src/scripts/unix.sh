# Lets Wings on your other computer run commands on this one, as you.
(
umask 077
mkdir -p ~/.ssh
grep -qxF '{{KEY}}' ~/.ssh/authorized_keys 2>/dev/null || printf '\n%s\n' '{{KEY}}' >> ~/.ssh/authorized_keys
host=$(ssh-keyscan -t ed25519 127.0.0.1 2>/dev/null | awk '$2 == "ssh-ed25519" { print $3; exit }')
if [ -z "$host" ]; then echo "{{OFF}} Then paste this again."; exit 1; fi
printf %s "$host" | openssl dgst -sha256 -hmac '{{TOKEN}}' | awk '{ print $NF }' > ~/.ssh/wings-{{PAIR}}
echo "Done. Type this in Wings: $(id -un)@$({{ADDRESS}})"
)
