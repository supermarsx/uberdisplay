/* Disposable external-PSK TLS 1.3 smoke; no sockets or persistent keys. */
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <openssl/rand.h>
#include <openssl/ssl.h>

static unsigned char secret[32], wrong[32];
static const unsigned char identity[] = "uberdisplay-test";
static const unsigned char aes256[] = {0x13, 0x02};
static const char hybrid[] = "SecP384r1MLKEM1024";
static const unsigned char *client_secret;

static SSL_SESSION *session(SSL *ssl, const unsigned char *key) {
    SSL_SESSION *s = SSL_SESSION_new();
    const SSL_CIPHER *cipher = SSL_CIPHER_find(ssl, aes256);
    assert(s && cipher && SSL_SESSION_set1_master_key(s, key, sizeof secret));
    assert(SSL_SESSION_set_cipher(s, cipher));
    assert(SSL_SESSION_set_protocol_version(s, TLS1_3_VERSION));
    return s;
}

static int use_psk(SSL *ssl, const EVP_MD *md, const unsigned char **id,
                   size_t *len, SSL_SESSION **s) {
    if (md && !EVP_MD_is_a(md, "SHA384")) return 0;
    *id = identity;
    *len = sizeof identity - 1;
    *s = session(ssl, client_secret);
    return 1;
}

static int find_psk(SSL *ssl, const unsigned char *id, size_t len, SSL_SESSION **s) {
    *s = NULL;
    if (len == sizeof identity - 1 && memcmp(id, identity, len) == 0) *s = session(ssl, secret);
    return 1;
}

static SSL_CTX *context(void) {
    SSL_CTX *ctx = SSL_CTX_new(TLS_method());
    assert(ctx && SSL_CTX_set_min_proto_version(ctx, TLS1_3_VERSION));
    assert(SSL_CTX_set_max_proto_version(ctx, TLS1_3_VERSION));
    assert(SSL_CTX_set_ciphersuites(ctx, "TLS_AES_256_GCM_SHA384"));
    assert(SSL_CTX_set1_groups_list(ctx, hybrid));
    assert(SSL_CTX_set_num_tickets(ctx, 0));
    return ctx;
}

static int tick(SSL *ssl) {
    if (SSL_is_init_finished(ssl)) return 1;
    int r = SSL_do_handshake(ssl);
    if (r == 1) return 1;
    int e = SSL_get_error(ssl, r);
    return (e == SSL_ERROR_WANT_READ || e == SSL_ERROR_WANT_WRITE) ? 0 : -1;
}

static void probe(int valid) {
    client_secret = valid ? secret : wrong;
    SSL_CTX *cc = context(), *sc = context();
    SSL_CTX_set_psk_use_session_callback(cc, use_psk);
    SSL_CTX_set_psk_find_session_callback(sc, find_psk);
    SSL *client = SSL_new(cc), *server = SSL_new(sc);
    BIO *cb = NULL, *sb = NULL;
    assert(client && server && BIO_new_bio_pair(&cb, 0, &sb, 0));
    SSL_set_bio(client, cb, cb);
    SSL_set_bio(server, sb, sb);
    SSL_set_connect_state(client);
    SSL_set_accept_state(server);
    int completed = 0, failed = 0;
    for (int i = 0; i < 32; ++i) {
        int a = tick(client), b = tick(server);
        if (a < 0 || b < 0) { failed = 1; break; }
        if (a && b) { completed = 1; break; }
    }
    if (valid) {
        assert(completed && !failed);
        assert(SSL_session_reused(client) && SSL_session_reused(server)); /* External PSK, fresh contexts. */
        const char *selected = SSL_group_to_name(client, SSL_get_negotiated_group(client));
        assert(selected && strcmp(selected, hybrid) == 0);
        assert(strcmp(SSL_get_cipher_name(client), "TLS_AES_256_GCM_SHA384") == 0);
        char out[8];
        assert(SSL_write(client, "UD frame", sizeof out) == sizeof out);
        assert(SSL_read(server, out, sizeof out) == sizeof out && memcmp(out, "UD frame", sizeof out) == 0);
        puts("Fresh external PSK + P-384/ML-KEM-1024 + AES-256-GCM: verified");
    } else {
        assert(!completed && failed);
        puts("Wrong PSK rejected before application data");
    }
    SSL_free(client); SSL_free(server); SSL_CTX_free(cc); SSL_CTX_free(sc);
}

int main(void) {
    assert(RAND_bytes(secret, sizeof secret) == 1);
    memcpy(wrong, secret, sizeof wrong);
    wrong[0] ^= 1;
    probe(1);
    probe(0);
    OPENSSL_cleanse(secret, sizeof secret);
    OPENSSL_cleanse(wrong, sizeof wrong);
    return 0;
}
