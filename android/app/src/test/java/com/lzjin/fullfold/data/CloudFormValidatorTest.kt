package com.lzjin.fullfold.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class CloudFormValidatorTest {

    private fun filled(provider: CloudProvider): Map<CloudFieldKey, String> = when (provider) {
        CloudProvider.S3 -> mapOf(
            CloudFieldKey.ENDPOINT to "https://s3.example.com",
            CloudFieldKey.BUCKET to "fullfold",
            CloudFieldKey.REGION to "auto",
            CloudFieldKey.PREFIX to "clips/",
            CloudFieldKey.ACCESS_KEY to "DEMO_ACCESS_ID",
            CloudFieldKey.SECRET_KEY to "demo_secret",
        )
        CloudProvider.WEBDAV -> mapOf(
            CloudFieldKey.WEBDAV_URL to "https://dav.example.com/dav/",
            CloudFieldKey.SYNC_DIR to "/Fullfold",
            CloudFieldKey.ACCOUNT to "alice@example.com",
            CloudFieldKey.APP_PASSWORD to "demo_pass",
        )
        CloudProvider.CLOUDFLARE -> mapOf(CloudFieldKey.PAIR_CODE to "qp_demo123")
    }

    @Test
    fun providersExposeExpectedFieldsExamplesAndMaskedAddresses() {
        assertEquals(
            listOf(
                CloudFieldKey.ENDPOINT,
                CloudFieldKey.BUCKET,
                CloudFieldKey.REGION,
                CloudFieldKey.PREFIX,
                CloudFieldKey.ACCESS_KEY,
                CloudFieldKey.SECRET_KEY,
            ),
            CloudProvider.S3.fields.map { it.key },
        )
        assertEquals(2, CloudProvider.S3.fields.count { it.optional })
        assertTrue(CloudProvider.S3.fields.first { it.key == CloudFieldKey.SECRET_KEY }.password)
        assertEquals(CloudFieldKey.ENDPOINT, CloudProvider.S3.addressKey)

        assertEquals(
            listOf(
                CloudFieldKey.WEBDAV_URL,
                CloudFieldKey.SYNC_DIR,
                CloudFieldKey.ACCOUNT,
                CloudFieldKey.APP_PASSWORD,
            ),
            CloudProvider.WEBDAV.fields.map { it.key },
        )
        assertTrue(CloudProvider.WEBDAV.fields.first { it.key == CloudFieldKey.APP_PASSWORD }.password)

        assertEquals(listOf(CloudFieldKey.PAIR_CODE), CloudProvider.CLOUDFLARE.fields.map { it.key })
        assertTrue(CloudProvider.CLOUDFLARE.fields.single().password)
        assertEquals(null, CloudProvider.CLOUDFLARE.addressKey)
    }

    @Test
    fun requiredFieldsMustBeFilledBeforeTesting() {
        CloudProvider.entries.forEach { provider ->
            val result = CloudFormValidator.test(provider, provider.emptyValues())
            assertTrue("$provider should report missing fields", result is ConnectionTestResult.MissingFields)
        }
        // 可选字段留空不影响必填校验。
        val optionalBlank = filled(CloudProvider.S3) - CloudFieldKey.REGION - CloudFieldKey.PREFIX
        assertEquals(ConnectionTestResult.Success, CloudFormValidator.test(CloudProvider.S3, optionalBlank))

        val missingSecret = filled(CloudProvider.S3) - CloudFieldKey.SECRET_KEY
        assertEquals(
            ConnectionTestResult.MissingFields(listOf(CloudFieldKey.SECRET_KEY)),
            CloudFormValidator.test(CloudProvider.S3, missingSecret),
        )
        val blankAccount = filled(CloudProvider.WEBDAV) + (CloudFieldKey.ACCOUNT to "   ")
        assertEquals(
            ConnectionTestResult.MissingFields(listOf(CloudFieldKey.ACCOUNT)),
            CloudFormValidator.test(CloudProvider.WEBDAV, blankAccount),
        )
    }

    @Test
    fun s3AndWebDavRequireHttpSchemeOrUnreachableDemo() {
        assertEquals(
            ConnectionTestResult.Success,
            CloudFormValidator.test(CloudProvider.S3, filled(CloudProvider.S3)),
        )
        assertEquals(
            ConnectionTestResult.Success,
            CloudFormValidator.test(CloudProvider.WEBDAV, filled(CloudProvider.WEBDAV)),
        )

        val httpEndpoint = filled(CloudProvider.S3) + (CloudFieldKey.ENDPOINT to "http://minio.example.com")
        assertEquals(ConnectionTestResult.Success, CloudFormValidator.test(CloudProvider.S3, httpEndpoint))

        val badEndpoint = filled(CloudProvider.S3) + (CloudFieldKey.ENDPOINT to "s3.example.com")
        assertEquals(
            ConnectionTestResult.AddressUnreachable,
            CloudFormValidator.test(CloudProvider.S3, badEndpoint),
        )
        val badDav = filled(CloudProvider.WEBDAV) + (CloudFieldKey.WEBDAV_URL to "ftp://dav.example.com")
        assertEquals(
            ConnectionTestResult.AddressUnreachable,
            CloudFormValidator.test(CloudProvider.WEBDAV, badDav),
        )

        assertEquals(
            ConnectionTestResult.AddressUnreachable,
            CloudFormValidator.test(
                CloudProvider.S3,
                filled(CloudProvider.S3),
                CloudTestMode.UNREACHABLE,
            ),
        )
        assertEquals(
            ConnectionTestResult.AddressUnreachable,
            CloudFormValidator.test(
                CloudProvider.WEBDAV,
                filled(CloudProvider.WEBDAV),
                CloudTestMode.UNREACHABLE,
            ),
        )
        // 必填校验优先于演示失败模式。
        assertEquals(
            ConnectionTestResult.MissingFields(listOf(CloudFieldKey.ENDPOINT)),
            CloudFormValidator.test(
                CloudProvider.S3,
                filled(CloudProvider.S3) + (CloudFieldKey.ENDPOINT to ""),
                CloudTestMode.UNREACHABLE,
            ),
        )
    }

    @Test
    fun credentialErrorsMapToProviderSpecificMessages() {
        assertEquals(
            ConnectionTestResult.AuthFailed(CloudProvider.S3),
            CloudFormValidator.test(CloudProvider.S3, filled(CloudProvider.S3), CloudTestMode.BAD_CREDENTIALS),
        )
        assertEquals(
            ConnectionTestResult.AuthFailed(CloudProvider.WEBDAV),
            CloudFormValidator.test(CloudProvider.WEBDAV, filled(CloudProvider.WEBDAV), CloudTestMode.BAD_CREDENTIALS),
        )
        assertEquals(
            ConnectionTestResult.PairCodeExpired,
            CloudFormValidator.test(CloudProvider.CLOUDFLARE, filled(CloudProvider.CLOUDFLARE), CloudTestMode.BAD_CREDENTIALS),
        )
        // Cloudflare 仅接受成功/配对码无效两种演示模式，地址不可达回退成功。
        assertEquals(
            ConnectionTestResult.Success,
            CloudFormValidator.test(CloudProvider.CLOUDFLARE, filled(CloudProvider.CLOUDFLARE), CloudTestMode.UNREACHABLE),
        )
    }

    @Test
    fun successAndMessageMappingCoverAllResults() {
        val results = listOf(
            ConnectionTestResult.Success,
            ConnectionTestResult.AddressUnreachable,
            ConnectionTestResult.MissingFields(listOf(CloudFieldKey.BUCKET)),
            ConnectionTestResult.AuthFailed(CloudProvider.S3),
            ConnectionTestResult.AuthFailed(CloudProvider.WEBDAV),
            ConnectionTestResult.PairCodeExpired,
        )
        results.forEach { result ->
            assertTrue(result.messageRes() != 0)
        }
        assertTrue(ConnectionTestResult.Success.messageRes() != ConnectionTestResult.AddressUnreachable.messageRes())
    }
}
