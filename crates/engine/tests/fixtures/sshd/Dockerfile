FROM alpine:3.22
RUN apk add --no-cache openssh-server openssh-sftp-server \
 && adduser -D -u 1000 -s /bin/sh test \
 && echo 'test:amarre-bench-7f3kq9' | chpasswd \
 && mkdir -p /home/test/.ssh \
 && ln -s /dev/null /home/test/nullf
COPY sshd_config /etc/ssh/sshd_config
COPY ssh_host_ed25519_key ssh_host_ed25519_key.pub ssh_host_ed25519_key_alt ssh_host_ed25519_key_alt.pub /etc/ssh/
COPY id_ed25519.pub id_ed25519_enc.pub /tmp/
RUN chmod 600 /etc/ssh/ssh_host_ed25519_key /etc/ssh/ssh_host_ed25519_key_alt \
 && cat /tmp/id_ed25519.pub /tmp/id_ed25519_enc.pub > /home/test/.ssh/authorized_keys \
 && chmod 700 /home/test/.ssh && chmod 600 /home/test/.ssh/authorized_keys \
 && chown -R test:test /home/test/.ssh
EXPOSE 22
# The host key is chosen on the command line: TestServer::start_with_alt_host_key passes the alt one.
CMD ["/usr/sbin/sshd", "-D", "-e", "-h", "/etc/ssh/ssh_host_ed25519_key"]
