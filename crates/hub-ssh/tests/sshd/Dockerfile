# The sshd the hub-ssh tests (and the later remote-machine tests) connect to. Built by CI's
# check job on Linux; see `hub_ssh::testing`. No key is baked in for logging in: the tests make
# a client key when they start a container and put it in place then.
FROM ubuntu:24.04

RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      openssh-server curl wget ca-certificates iproute2 procps \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /run/sshd

# keyuser: password locked, keys only. pwuser: has the test password (`testing::PASSWORD`);
# public key login stays on, it just starts with no authorized_keys. root: keys only.
RUN useradd -m -s /bin/bash keyuser \
 && useradd -m -s /bin/bash pwuser \
 && echo 'pwuser:alweice-test-Pw1' | chpasswd

COPY hub-test.conf /etc/ssh/sshd_config.d/hub-test.conf

EXPOSE 22
# -e: the log goes to stderr, where `docker logs` reads it.
CMD ["/usr/sbin/sshd", "-D", "-e"]
