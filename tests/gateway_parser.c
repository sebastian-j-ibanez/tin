// Offline probe for synthetic test data only. Never calls freerdp_connect.
#include <freerdp/client/cmdline.h>
#include <freerdp/freerdp.h>
#include <stdio.h>

int main(int argc, char **argv)
{
    freerdp *client = freerdp_new();
    if (!client || !freerdp_context_new(client))
        return 1;
    rdpSettings *settings = client->context->settings;
    int rc = freerdp_client_settings_parse_command_line_arguments(settings, argc, argv, FALSE);
    if (rc == 0 && freerdp_settings_get_bool(settings, FreeRDP_GatewayEnabled) &&
        freerdp_settings_get_bool(settings, FreeRDP_AutoDenyCertificate) &&
        !freerdp_settings_get_bool(settings, FreeRDP_AutoAcceptCertificate) &&
        !freerdp_settings_get_bool(settings, FreeRDP_IgnoreCertificate)) {
        if (freerdp_settings_get_bool(settings, FreeRDP_RedirectClipboard))
            printf("%u\n", freerdp_settings_get_uint32(settings, FreeRDP_ClipboardFeatureMask));
        else
            printf("off\n");
        const char *domain = freerdp_settings_get_string(settings, FreeRDP_GatewayDomain);
        printf("%s\n%u\n%s\n%s\n%d %d %d\n%s\n%s",
               freerdp_settings_get_string(settings, FreeRDP_GatewayHostname),
               freerdp_settings_get_uint32(settings, FreeRDP_GatewayPort),
               freerdp_settings_get_string(settings, FreeRDP_GatewayUsername),
               domain ? domain : "",
               freerdp_settings_get_bool(settings, FreeRDP_GatewayBypassLocal),
               freerdp_settings_get_bool(settings, FreeRDP_GatewayRpcTransport),
               freerdp_settings_get_bool(settings, FreeRDP_GatewayHttpTransport),
               freerdp_settings_get_string(settings, FreeRDP_Password),
               freerdp_settings_get_string(settings, FreeRDP_GatewayPassword));
    } else {
        rc = 1;
    }
    freerdp_context_free(client);
    freerdp_free(client);
    return rc;
}
